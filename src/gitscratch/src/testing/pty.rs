//! A pseudo-terminal of a size that a test chose.
//!
//! A tool that lays text out for a terminal measures the width of that
//! terminal. `cargo test` gives the test binary the terminal of whoever started
//! the run. So a test that lets the tool measure that terminal gets one answer
//! in a wide window and another answer in a narrow one. A test therefore opens
//! a pseudo-terminal of a size it chose, and gives it to the child.
//!
//! A test gives the terminal to the child in one of five shapes.
//!
//! - [`Pty::give_as_controlling_terminal`] makes the pseudo-terminal the
//!   controlling terminal of the child. `/dev/tty` in the child then resolves
//!   to it, whatever standard output points at. A test of a layout needs this
//!   shape, with standard output on a pipe that the test reads.
//! - [`Pty::run_with_stdout_on_terminal`] does the same, and also puts
//!   standard output of the child on the pseudo-terminal and reads back what
//!   the child wrote there. A test of a tool that decides color by whether
//!   standard output is a terminal needs this shape.
//! - [`Pty::run_with_output_on_terminal`] does the same as the second shape,
//!   and also puts standard error of the child on the pseudo-terminal. A test
//!   of a tool that draws a display on standard error only when that stream is
//!   a terminal needs this shape.
//! - [`Pty::run_with_stdin_on_terminal`] does the same as the first shape, and
//!   also puts standard input of the child on the pseudo-terminal and types an
//!   answer into it. A test of a tool that asks a question only when a person
//!   can answer it needs this shape.
//! - [`Pty::run_within`] does the same as the third shape, and also stops a
//!   child that does not end in a time limit. A test of a child that can wait
//!   for input from its terminal needs this shape.
//!
//! Each shape also gives the child a terminal type. A child whose command
//! states no `TERM` sees `TERM=xterm-256color`, the value of [`Pty::TERM`]. A
//! tool that draws a display reads `TERM` first, and draws nothing for `dumb`
//! or for no `TERM`. A test that inherits the `TERM` of the run thus passes in
//! a terminal and fails on a GitHub runner, which sets no `TERM`. A `TERM` that
//! the command sets or removes wins, so a test of a `dumb` terminal or of no
//! terminal type states that on its command.
//!
//! A pseudo-terminal that nobody sized reports zero columns, and the
//! `TIOCGWINSZ` ioctl succeeds on it. Every terminal here therefore arrives
//! sized, and the size arrives with the `openpty` call so that no window of the
//! wrong size ever exists.
//!
//! The helper lives in `gitscratch` because `grind` and `grime` both need it. A
//! copy in each tool puts the same `unsafe` code in two places, and the two
//! copies part company on the day one of them changes.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Output, Stdio};
use std::ptr;
use std::time::{Duration, Instant};

/// The name of the variable that holds the type of a terminal.
const TERM_VARIABLE: &str = "TERM";

/// The pause of [`Pty::run_within`] between two looks at a child and at a
/// terminal that holds no bytes.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// A pseudo-terminal of a size that a test chose.
///
/// The master end holds the pseudo-terminal alive, and the slave end is the
/// terminal that the child takes as its own. Both ends stay open for the life
/// of the value, so a test keeps the value until its child is done.
///
/// Each end is an [`OwnedFd`], so each descriptor closes when the value drops,
/// on the path of a panic too. A test that leaks a descriptor for each run
/// empties the table of the process, and the tests of one target share one
/// process. A pseudo-terminal is scarce as well. Every process of the machine
/// shares one supply of them, and `openpty` fails when that supply is empty.
/// Each end also closes on the exec of a child, so a child holds the terminal
/// only where a test gives the terminal to it.
pub struct Pty {
    /// The master end. It carries every byte that reaches the terminal, and it
    /// keeps the pseudo-terminal alive until the value drops.
    master: OwnedFd,
    /// The slave end. It becomes the controlling terminal of the child.
    slave: OwnedFd,
}

impl Pty {
    /// The number of rows of every pseudo-terminal here.
    ///
    /// A layout reads the columns and no row, so this number reaches nothing
    /// that a test of a layout asserts. It is above zero because a terminal of
    /// zero rows carries no window, and `termsize` refuses such a terminal. A
    /// tool then falls back to its default width.
    pub const ROWS: u16 = 24;

    /// The terminal type that the child sees when its command states no
    /// `TERM`.
    ///
    /// The type names a terminal that draws color and moves the cursor, as the
    /// terminal of a person does. A tool that reads the type therefore draws
    /// what it draws for a person.
    pub const TERM: &'static str = "xterm-256color";

    /// Open a pseudo-terminal `columns` columns wide, which gives back each
    /// byte as the child wrote it.
    ///
    /// The terminal has the default modes of the system, less one: output
    /// processing is off. With output processing on, the terminal changes each
    /// newline into a carriage return and a newline on its way to the master
    /// end. A test that compares the bytes of a tool on a terminal with the
    /// bytes of the same tool on a pipe then compares two different texts.
    ///
    /// The modes change before any child exists, so no child ever writes to a
    /// terminal that changes its bytes. They change after the `openpty` call
    /// and not in it. To give `openpty` a set of modes, the helper needs the
    /// default modes of the system, and only a new terminal reports them.
    ///
    /// # Returns
    /// The two ends of a pseudo-terminal that reports `columns` columns by
    /// [`Pty::ROWS`] rows.
    ///
    /// # Panics
    /// Panics when the system opens no pseudo-terminal, when an end does not
    /// take the close-on-exec flag, or when the terminal does not give or take
    /// its modes.
    pub fn open(columns: u16) -> Self {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let mut size = libc::winsize {
            ws_row: Self::ROWS,
            ws_col: columns,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };

        // SAFETY: `openpty` writes one file descriptor to each of the first two
        // pointers, and both point at a live local variable. The two null
        // pointers are the documented way to ask for the default terminal modes
        // and to ask for no name of the slave device. The last pointer is the
        // size of the window, and it points at a live local variable that
        // outlives the call.
        //
        // The size goes in as a raw `*mut` pointer, not as `&mut size`. The
        // `libc` crate declares that parameter `*mut winsize` on macOS and
        // `*const winsize` on Linux. A `*mut` pointer converts to both, but a
        // `&mut` reference to a `*const` parameter makes clippy report
        // `unnecessary_mut_passed` on Linux.
        let result = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::from_mut(&mut size),
            )
        };
        assert_eq!(
            result,
            0,
            "openpty must give a pseudo-terminal: {}",
            io::Error::last_os_error()
        );

        // SAFETY: `openpty` succeeded, so each variable holds a descriptor that
        // it opened for this call. Nothing else owns either descriptor, so each
        // `OwnedFd` is the one owner of its descriptor, and it closes that
        // descriptor one time, when it drops.
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };

        // Both ends close on the exec of a child. `openpty` takes no such flag,
        // so each end otherwise reaches every child that this process starts,
        // and each such child holds the terminal open for as long as it runs.
        // A child of this terminal still gets it. Its standard output is a copy
        // that the spawn puts in place, and the claim of the controlling
        // terminal runs between the fork and the exec, where the flag changes
        // nothing. A fork in the few instructions between `openpty` and these
        // calls still takes a copy.
        for end in [&master, &slave] {
            // SAFETY: `fcntl` with `F_SETFD` reads no pointer, and the
            // descriptor is open, because an `OwnedFd` owns it.
            let flagged = unsafe { libc::fcntl(end.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
            assert_ne!(
                flagged,
                -1,
                "each end of the terminal must close on an exec: {}",
                io::Error::last_os_error()
            );
        }

        let mut modes = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: `tcgetattr` writes one `termios` through the pointer, which
        // points at storage of that type that outlives the call. The descriptor
        // is the slave end, which is open.
        let given = unsafe { libc::tcgetattr(slave.as_raw_fd(), modes.as_mut_ptr()) };
        assert_eq!(
            given,
            0,
            "the terminal must give its modes: {}",
            io::Error::last_os_error()
        );
        // SAFETY: `tcgetattr` succeeded, so it wrote every field of the
        // `termios`.
        let mut modes = unsafe { modes.assume_init() };
        modes.c_oflag &= !libc::OPOST;
        // SAFETY: `tcsetattr` reads one `termios` through the pointer, which
        // points at a live local value. The descriptor is the slave end, which
        // is open.
        let taken = unsafe { libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &modes) };
        assert_eq!(
            taken,
            0,
            "the terminal must take its modes: {}",
            io::Error::last_os_error()
        );

        Pty { master, slave }
    }

    /// Give the child of `command` a session of its own, and this terminal as
    /// its controlling terminal.
    ///
    /// The child starts a session of its own and then claims the slave end as
    /// its controlling terminal. `/dev/tty` in the child therefore resolves to
    /// this pseudo-terminal, whatever standard output points at. The new
    /// session also drops the terminal that the child inherited, so the child
    /// never reaches the terminal of whoever started the run.
    ///
    /// When the command states no `TERM`, the method sets `TERM` to
    /// [`Pty::TERM`]. A command states `TERM` when it sets it or removes it, so
    /// the value of the caller wins, and a removal stays a removal. The
    /// environment of the run never decides the type: a command that inherits
    /// everything still gets [`Pty::TERM`], and so does a command that cleared
    /// its environment and set no `TERM`. A change that the caller makes to the
    /// command after this call wins too.
    ///
    /// The command keeps a copy of the slave end of its own for the claim. So
    /// the claim reads a descriptor that is open when the child starts, and a
    /// caller that drops this value too early cannot aim the claim at a
    /// descriptor that another open took over. Keep the value alive for the
    /// whole run all the same, because the master end keeps the terminal
    /// alive.
    ///
    /// # Arguments
    /// * `command` - The command to start the child from. This method sets its
    ///   `TERM` when it states none, and the caller sets every other part of
    ///   it.
    ///
    /// # Panics
    /// Panics when the system gives no copy of the slave end.
    pub fn give_as_controlling_terminal(&self, command: &mut Command) {
        let states_term = command.get_envs().any(|(name, _)| name == TERM_VARIABLE);
        if !states_term {
            command.env(TERM_VARIABLE, Self::TERM);
        }

        let slave = self
            .slave
            .try_clone()
            .expect("the system must give a copy of the slave end for the claim");

        // SAFETY: the closure runs in the child between the fork and the exec,
        // and it calls two functions. `setsid` and `ioctl` are both
        // async-signal-safe, and neither one touches memory of this process:
        // the ioctl takes the request `TIOCSCTTY`, which reads no pointer. The
        // child is never a process group leader in that window, because the
        // fork gave it a new process id and the process group is still the one
        // of the parent, so the one documented failure of `setsid` cannot
        // happen.
        unsafe {
            command.pre_exec(move || {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the child gets a different terminal in the next call, and ttydetach gives it none"
                )]
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }

                #[expect(
                    clippy::disallowed_methods,
                    reason = "the ban covers the read of a window, and `TIOCSCTTY` reads none. It claims the pseudo-terminal as the controlling terminal of the child, and termsize offers no call for that"
                )]
                if libc::ioctl(slave.as_raw_fd(), libc::c_ulong::from(libc::TIOCSCTTY), 0) == -1 {
                    return Err(io::Error::last_os_error());
                }

                Ok(())
            });
        }
    }

    /// Run `command` with its standard output on this terminal, and give back
    /// what the child left behind.
    ///
    /// A tool that decides color by whether standard output is a terminal
    /// needs this shape of run. A pipe is not a terminal, so a test that reads
    /// standard output through a pipe never sees the color that a person at a
    /// terminal sees.
    ///
    /// Standard input of the child is null, as [`Command::output`] gives it.
    /// Standard error is a pipe, so a test can print what the child said about
    /// a failure. The bytes of standard output come back from the master end,
    /// which carries every byte that reaches the terminal.
    ///
    /// The method takes the value, because the read of the master end ends
    /// only when no copy of the slave end is left open, and the value holds
    /// one. So when the child starts, the method closes every copy that this
    /// process holds. The read then ends when the child and its own children
    /// close theirs. A child that leaves a process behind with the terminal
    /// still open holds the read open for as long as that process lives.
    ///
    /// The master end is read on a thread of its own, while the calling thread
    /// reads standard error and then waits for the child. A child that writes
    /// more than a buffer holds stops until somebody reads that buffer. A read
    /// of one stream to its end before a read of the other therefore deadlocks
    /// on output bigger than a buffer, and a wait before either read deadlocks
    /// on less.
    ///
    /// The terminal is also the controlling terminal of the child, as
    /// [`Pty::give_as_controlling_terminal`] makes it. A tool that measures its
    /// width through `/dev/tty` then measures this terminal, and not the
    /// terminal of whoever started the run.
    ///
    /// # Arguments
    /// * `command` - The command to start the child from. This method sets its
    ///   three standard streams, and its `TERM` when it states none. The
    ///   caller sets every other part of it.
    ///
    /// # Returns
    /// The exit status of the child, every byte it wrote to the terminal, and
    /// every byte it wrote to standard error, in the shape that
    /// [`Command::output`] gives.
    ///
    /// # Panics
    /// Panics when the system gives no copy of the slave end, when the child
    /// does not start, when a read of the master end fails for a reason other
    /// than the end of the output, or when the wait for the child fails.
    pub fn run_with_stdout_on_terminal(self, command: Command) -> Output {
        self.run_on_terminal(command, false)
    }

    /// The one body of the two runs that put standard output on the terminal
    /// and wait for the end of the output.
    ///
    /// `stderr_on_terminal` picks where standard error goes: to the terminal
    /// when it is true, and to a pipe that the method reads when it is false.
    fn run_on_terminal(self, command: Command, stderr_on_terminal: bool) -> Output {
        let (child, reader) = self.start_on_terminal(command, stderr_on_terminal, |master| {
            let (ready, is_ready) = std::sync::mpsc::channel();
            let reader = std::thread::spawn(move || {
                // A failed send has no effect on the read.
                let _ = ready.send(());
                read_until_hangup(master)
            });
            // The spawn of the child waits until the reader thread runs. An
            // error here means that the thread panicked, and the join reports
            // that panic.
            let _ = is_ready.recv();
            reader
        });
        let finished = child
            .wait_with_output()
            .unwrap_or_else(|error| panic!("the wait for the child must succeed: {error}"));
        let stdout = reader
            .join()
            .expect("the reader of the master end must not panic")
            .unwrap_or_else(|error| {
                panic!("the master end must give back what the child wrote: {error}")
            });

        Output { stdout, ..finished }
    }

    /// Start the child of `command` with its standard output on this terminal,
    /// and give back the child and the result of `take_master`.
    ///
    /// Standard input of the child is null. `stderr_on_terminal` picks where
    /// standard error goes, as in [`Pty::run_on_terminal`]. When the method
    /// returns, this process holds no copy of the slave end.
    ///
    /// `take_master` gets the master end before the child starts, thus a
    /// caller can start its reader there. macOS waits about 600 ms for a
    /// reader when a child closes the terminal, and then drops the output. A
    /// reader that starts after the child can thus lose the output of a fast
    /// child on a loaded machine.
    fn start_on_terminal<R>(
        self,
        mut command: Command,
        stderr_on_terminal: bool,
        take_master: impl FnOnce(OwnedFd) -> R,
    ) -> (Child, R) {
        self.give_as_controlling_terminal(&mut command);
        let stdout = self
            .slave
            .try_clone()
            .expect("the system must give a copy of the slave end for standard output");
        let stderr = if stderr_on_terminal {
            Stdio::from(
                self.slave
                    .try_clone()
                    .expect("the system must give a copy of the slave end for standard error"),
            )
        } else {
            Stdio::piped()
        };
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);

        let Pty { master, slave } = self;
        let taken = take_master(master);
        let child = command.spawn();

        // Every copy of the slave end that this process holds closes here: the
        // copies that the command holds for standard output and, when
        // `stderr_on_terminal` is true, for standard error, and the copy that
        // the terminal opened with. The child holds the rest. They close before
        // the result of the spawn is read, so a child that did not start still
        // ends the read of a reader that `take_master` started.
        drop(command);
        drop(slave);

        let child = child.unwrap_or_else(|error| panic!("the child must start: {error}"));
        (child, taken)
    }

    /// Run `command` with its standard output and its standard error on this
    /// terminal, and give back what the child wrote there.
    ///
    /// A tool that draws a display on standard error only when that stream is a
    /// terminal needs this shape. A person at a terminal sees both streams in
    /// one place, in the order that the child wrote them. So the bytes of both
    /// streams come back together from the master end, and the `stderr` of the
    /// result is empty.
    ///
    /// # Arguments
    /// * `command` - The command to start the child from. This method sets its
    ///   three standard streams, and its `TERM` when it states none. The
    ///   caller sets every other part of it.
    ///
    /// # Returns
    /// The exit status of the child, and every byte it wrote to the terminal
    /// in `stdout`, in the shape that [`Command::output`] gives.
    ///
    /// # Panics
    /// Panics in the same cases as [`Pty::run_with_stdout_on_terminal`].
    pub fn run_with_output_on_terminal(self, command: Command) -> Output {
        self.run_on_terminal(command, true)
    }

    /// Run `command` as [`Pty::run_with_output_on_terminal`] does, and stop a
    /// child that does not end in `limit`.
    ///
    /// The run waits for the child and not for the end of the output. A process
    /// that the child leaves behind can hold the terminal open, thus the run
    /// ends when the child ended and the terminal holds no more bytes. The
    /// calling thread does the reads, thus no late reader can lose bytes.
    ///
    /// # Arguments
    /// * `limit` - The longest time of the whole run.
    /// * `command` - The command to start the child from. This method sets its
    ///   three standard streams, and its `TERM` when it states none.
    ///
    /// # Returns
    /// The exit status of the child, and every byte that reached the terminal
    /// in `stdout`. The `stderr` of the result is empty.
    ///
    /// # Panics
    /// Panics when the run does not end in `limit`. The method then kills the
    /// child, and the message holds the text that the terminal got. Panics also
    /// when the child does not start, or when a call on the child or on the
    /// terminal fails.
    pub fn run_within(self, limit: Duration, command: Command) -> Output {
        let (mut child, master) = self.start_on_terminal(command, true, |master| master);

        // SAFETY: `fcntl` with `F_GETFL` reads no pointer, and the descriptor
        // is open, because an `OwnedFd` owns it.
        let flags = unsafe { libc::fcntl(master.as_raw_fd(), libc::F_GETFL) };
        assert_ne!(
            flags,
            -1,
            "the master end must give its flags: {}",
            io::Error::last_os_error()
        );
        // SAFETY: `fcntl` with `F_SETFL` reads no pointer, and the descriptor
        // is open, because an `OwnedFd` owns it.
        let set =
            unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
        assert_ne!(
            set,
            -1,
            "the master end must not block a read: {}",
            io::Error::last_os_error()
        );

        let mut master = File::from(master);
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 4096];
        let start = Instant::now();
        loop {
            // The look at the child comes before the read. If the child ended
            // before a read that finds nothing, each byte of it is in `bytes`.
            let ended = child
                .try_wait()
                .unwrap_or_else(|error| panic!("the wait for the child must succeed: {error}"));
            let empty = match master.read(&mut chunk) {
                Ok(0) => true,
                Ok(count) => {
                    bytes.extend_from_slice(&chunk[..count]);
                    false
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => false,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.raw_os_error() == Some(libc::EIO) =>
                {
                    true
                }
                Err(error) => panic!("the master end must give back the output: {error}"),
            };

            if let (true, Some(status)) = (empty, ended) {
                return Output {
                    status,
                    stdout: bytes,
                    stderr: Vec::new(),
                };
            }
            // Each turn looks at the time, thus a process that writes with no
            // end cannot extend the run.
            if start.elapsed() >= limit {
                child.kill().expect("the system must kill the child");
                child.wait().expect("the system must reap the child");
                panic!(
                    "the child did not end in {limit:?}, and it wrote:\n{}",
                    String::from_utf8_lossy(&bytes)
                );
            }
            if empty {
                std::thread::sleep(POLL_INTERVAL);
            }
        }
    }

    /// Run `command` with its standard input on this terminal, and type
    /// `typed` into the terminal.
    ///
    /// A tool that asks a question only when a person can answer it looks for
    /// a terminal on standard input. A test of that question needs this shape
    /// of run. Standard output and standard error of the child are pipes, so a
    /// test reads what the tool said in the shape that [`Command::output`]
    /// gives. The terminal is also the controlling terminal of the child, as
    /// [`Pty::give_as_controlling_terminal`] makes it.
    ///
    /// The bytes go into the terminal after the child starts and before this
    /// process closes its own copy of the slave end. The terminal thus always
    /// takes them, also from a child that ends at once. The terminal keeps
    /// them until the child reads standard input. A child that never reads
    /// them still ends, and the bytes go away with the terminal. The terminal
    /// is in its default modes, so the child reads one line at a time.
    /// Give a short answer that ends in a newline, the same as a person types.
    ///
    /// The terminal echoes each byte back to the master end. A thread reads
    /// the master end until the child closes the terminal, so neither the
    /// echo nor a write of the child to `/dev/tty` can fill the terminal and
    /// stop the child. That thread discards what it reads.
    ///
    /// # Arguments
    /// * `command` - The command to start the child from. This method sets its
    ///   three standard streams, and its `TERM` when it states none. The
    ///   caller sets every other part of it.
    /// * `typed` - The bytes that a person types into the terminal, for
    ///   example `b"y\n"`.
    ///
    /// # Returns
    /// The exit status of the child, and every byte it wrote to standard
    /// output and to standard error, in the shape that [`Command::output`]
    /// gives.
    ///
    /// # Panics
    /// Panics when the system gives no copy of the slave end, when the child
    /// does not start, when the terminal does not take the typed bytes, when a
    /// read of the master end fails for a reason other than the end of the
    /// output, or when the wait for the child fails.
    pub fn run_with_stdin_on_terminal(self, mut command: Command, typed: &[u8]) -> Output {
        self.give_as_controlling_terminal(&mut command);
        let stdin = self
            .slave
            .try_clone()
            .expect("the system must give a copy of the slave end for standard input");
        command
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let Pty { master, slave } = self;
        let child = command.spawn();
        // The copy of the slave end that the command holds for standard input
        // closes here. The copy that the terminal opened with stays open until
        // the typed bytes are in, so the write cannot meet a closed terminal.
        drop(command);
        let child = child.unwrap_or_else(|error| panic!("the child must start: {error}"));

        let mut master = File::from(master);
        master
            .write_all(typed)
            .unwrap_or_else(|error| panic!("the terminal must take the typed bytes: {error}"));
        let reader = std::thread::spawn(move || read_until_hangup(OwnedFd::from(master)));
        drop(slave);

        let finished = child
            .wait_with_output()
            .unwrap_or_else(|error| panic!("the wait for the child must succeed: {error}"));
        reader
            .join()
            .expect("the reader of the master end must not panic")
            .unwrap_or_else(|error| panic!("the master end must give back the echo: {error}"));

        finished
    }
}

/// Read `master` until no copy of the slave end is left open.
///
/// When the last copy of the slave end closes, the read of the master end
/// gives 0 bytes or fails with `EIO`, and which of the two depends on the
/// system. Both are the end of the output, not an error.
///
/// # Errors
/// Returns the error of a read that fails for any other reason.
fn read_until_hangup(master: OwnedFd) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    match File::from(master).read_to_end(&mut bytes) {
        Ok(_) => Ok(bytes),
        // `read_to_end` keeps every byte it read before the error, so the
        // output is whole.
        Err(error) if error.raw_os_error() == Some(libc::EIO) => Ok(bytes),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exit status of the child of the test that found no marker file.
    const NO_MARKER_STATUS: i32 = 3;

    /// The taker of the master end runs before the child exists.
    ///
    /// macOS waits about 600 ms for a reader when a child closes the terminal,
    /// and then drops the output. A reader that starts after the child can thus
    /// lose all of the output of a fast child on a loaded machine.
    ///
    /// The child of this test looks for a file that `take_master` makes. It
    /// looks before its `exec`, and the spawn returns only after the `exec`,
    /// thus the result does not depend on the speed of the machine.
    #[test]
    fn the_taker_of_the_master_end_runs_before_the_child_starts() {
        let directory = tempfile::tempdir().expect("the system must give a temporary directory");
        let marker = directory.path().join("the-taker-ran");
        let marker_path = std::ffi::CString::new(marker.as_os_str().as_encoded_bytes())
            .expect("the path of a temporary directory holds no NUL");
        let mut command = childenv::fixture_command("true");
        // SAFETY: the closure calls only `access` and `_exit`, which are
        // async-signal-safe, and it reads a string that the parent made before
        // the fork.
        unsafe {
            command.pre_exec(move || {
                if libc::access(marker_path.as_ptr(), libc::F_OK) != 0 {
                    libc::_exit(NO_MARKER_STATUS);
                }
                Ok(())
            });
        }

        // The test keeps the master end until the child ended. A terminal
        // with no master end sends SIGHUP to the child.
        let (mut child, master) = Pty::open(80).start_on_terminal(command, false, |master| {
            File::create(&marker).expect("the test must make its marker file");
            master
        });

        let status = child.wait().expect("the wait for the child must succeed");
        drop(master);
        assert!(
            status.success(),
            "the child started before the taker of the master end ran: {status}"
        );
    }
}

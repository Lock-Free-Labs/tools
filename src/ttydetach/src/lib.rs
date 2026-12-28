//! ttydetach — starts a child process that cannot reach the terminal of the
//! person.
//!
//! A closed standard input and captured output streams do not keep a child off
//! the terminal. A program can open the terminal by its name: `/dev/tty` on
//! Unix, `CONIN$` on Windows. ssh does this to ask for a passphrase, and an
//! interactive shell does it for job control.
//!
//! # What an interactive shell does to a terminal
//!
//! A test or a tool starts `$SHELL -ic <script>` to read the functions and the
//! aliases of the person. The shell opens `/dev/tty`, also when its standard
//! input is `/dev/null`, and it asks for the foreground. If a different process
//! group has the foreground:
//!
//! - `bash` sends SIGTTIN to its whole process group. That group also holds the
//!   parent of the shell. Under a hook, it holds `cargo test`, the hook, and the
//!   `git commit` of the person, thus all of them stop (issue #1059). The bash
//!   3.2 of macOS does not open `/dev/tty`, and it does this only if its standard
//!   error is the terminal.
//! - `zsh` makes a process group of its own and takes the foreground. If it leads
//!   its process group already, it stops with SIGTTOU.
//!
//! Two shells at the same time are sufficient for this, because the first one
//! takes the foreground from the second one.
//!
//! # What this crate does
//!
//! [`detach_from_terminal`] starts the child in a session of its own. Such a
//! session has no terminal, thus `bash` and `zsh` turn job control off and
//! continue. [`interactive_shell`] is the one entrance for a shell with `-i` and
//! `-c`, and `repo_guards::interactive_shell` refuses such a shell in each other
//! crate.
//!
//! - **A Ctrl-C does not reach the child.** The terminal sends SIGINT to its
//!   foreground group, and the child is not in it. A caller that must stop its
//!   child sends the signal itself. The child leads a process group whose id is
//!   the process id of the child.
//! - **`bash` writes two lines to its standard error** when it finds no
//!   terminal: `cannot set terminal process group` and `no job control in this
//!   shell`. A caller that shows the standard error of the shell shows them too.
//!
//! # A program that must get the terminal
//!
//! Do not use this crate for a child that the person talks to. `chf` replaces
//! itself with the shell of the person, and that shell keeps the terminal.

use std::ffi::OsStr;
use std::process::Command;

/// The flags of a shell that reads the startup files of the person (`-i`) and
/// then runs the script in the next argument (`-c`).
const INTERACTIVE_SCRIPT_FLAGS: &str = "-ic";

/// Gives the command that runs `script` in an interactive shell with no
/// terminal.
///
/// Interactive is necessary for a script that calls a function or an alias of
/// the person. They exist only in a shell that read its startup file, and only
/// `-i` makes a shell read it.
///
/// # Arguments
/// * `command` - A command for the shell, with no arguments. It comes from
///   `childenv::command` in a tool, and from `childenv::fixture_command` in a
///   test. The caller sets the environment and the standard streams, before or
///   after this call.
/// * `script` - The script. The shell gets it as one argument.
///
/// # Errors of the spawn
/// See [`detach_from_terminal`].
#[must_use]
pub fn interactive_shell(mut command: Command, script: impl AsRef<OsStr>) -> Command {
    command.arg(INTERACTIVE_SCRIPT_FLAGS).arg(script);
    detach_from_terminal(&mut command);
    command
}

/// Arranges for the child of `command` to run detached from the terminal, thus
/// no process below it can open the terminal.
///
/// Each platform has its own way: a session of its own on Unix, and no console
/// on Windows. On a platform that is neither, the function does nothing.
///
/// On Unix, the child calls `setsid` before the exec. The leader of a new
/// session has no controlling terminal until it takes one, thus
/// `open("/dev/tty")` gives `ENXIO` to the child and to each process below it.
/// OpenSSH then runs `SSH_ASKPASS`, or it stops with a message.
///
/// # Errors of the spawn
/// If `setsid` fails, the spawn of `command` gives that error, and no child
/// runs. A child that kept the terminal with no message is the defect that this
/// crate prevents. `setsid` fails only for a process that leads its process group
/// already. A new child does not, unless the caller sets
/// [`process_group(0)`](std::os::unix::process::CommandExt::process_group).
#[cfg(unix)]
pub fn detach_from_terminal(command: &mut Command) {
    use std::io;
    use std::os::unix::process::CommandExt;

    // SAFETY: the closure runs in the child between the fork and the exec, where
    // only async-signal-safe functions are correct. `setsid` is such a function
    // (POSIX.1-2017, "Signal Concepts"). It takes no argument and touches no
    // memory of this process. An error of the system holds only a number, thus
    // the closure does not allocate.
    unsafe {
        command.pre_exec(|| {
            #[expect(
                clippy::disallowed_methods,
                reason = "this is the helper that the ban points every other caller at"
            )]
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// `DETACHED_PROCESS` of `CreateProcess`: the new process does not get the
/// console of its parent, and Windows gives it no console of its own.
///
/// `CREATE_NEW_CONSOLE` is the opposite, and `CreateProcess` refuses the two
/// together. `CREATE_NO_WINDOW` only hides a console that the child still has
/// and can still read. The Win32 ABI fixes the number, thus a constant is better
/// than a dependency on `windows-sys`.
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;

/// Arranges for the child of `command` to run detached from the console. See the
/// Unix arm above.
///
/// Windows has no `/dev/tty`, but it has the same defect: OpenSSH for Windows
/// asks for a passphrase through `CONIN$`, which opens the console that the child
/// got from its parent. A closed standard input and captured output streams do
/// not stop that. With [`DETACHED_PROCESS`], `CONIN$` and `CONOUT$` do not open
/// for the child or for a process below it. The flag does not change the standard
/// streams.
///
/// **No test covers this arm**, because no Windows machine runs the tests of this
/// repository. A build for `x86_64-pc-windows-msvc` is its only check.
#[cfg(windows)]
pub fn detach_from_terminal(command: &mut Command) {
    use std::os::windows::process::CommandExt;

    command.creation_flags(DETACHED_PROCESS);
}

/// Does nothing. This code knows no terminal on a platform that is neither Unix
/// nor Windows, and the arm lets the crate compile there.
#[cfg(not(any(unix, windows)))]
pub fn detach_from_terminal(_command: &mut Command) {}

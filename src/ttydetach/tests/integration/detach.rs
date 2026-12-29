//! Tests of a child that has no terminal, from a background process group of a
//! pseudo-terminal.
//!
//! A test run with no controlling terminal, as in CI, cannot show the defect.
//! Thus each test here gets a pseudo-terminal of its own through
//! `gitscratch::testing::background`. One shell is sufficient, thus no test
//! depends on a race between two shells.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gitscratch::testing::background::{run_in_background, BackgroundRun, Ended};
use ttydetach::{detach_from_terminal, interactive_shell};

/// The function that the startup file of each shell defines. Only an
/// interactive shell reads that file, thus only such a shell knows the name.
const FUNCTION: &str = "defined_in_the_startup_file";

/// The exit status of [`FUNCTION`].
const FUNCTION_STATUS: i32 = 7;

/// The exit status of [`OPEN_THE_TERMINAL`] for a child that has a terminal.
const HAS_A_TERMINAL: i32 = 3;

/// A script that exits with [`HAS_A_TERMINAL`] if it can open its terminal, and
/// with 0 if it cannot. The open runs in a subshell, because a redirection that
/// fails ends the shell that holds it.
const OPEN_THE_TERMINAL: &str = "if ( exec 3<>/dev/tty ) 2>/dev/null; then exit 3; fi; exit 0";

/// Finds the shell `name`: the fixed path first, then `PATH`. Writes the reason
/// of the skip if the shell is not installed.
fn installed(name: &str) -> Option<PathBuf> {
    let fixed = PathBuf::from("/bin").join(name);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::iter::once(fixed)
        .chain(std::env::split_paths(&path).map(|directory| directory.join(name)))
        .find(|candidate| candidate.is_file());
    if found.is_none() {
        eprintln!("skipped: {name} is not installed");
    }
    found
}

/// A shell that keeps the terminal, which is what `interactive_shell` replaces.
fn shell_that_keeps_the_terminal(mut command: Command, script: &str) -> Command {
    command.arg("-ic").arg(script);
    command
}

/// Starts the shell `name` through `start`, from a background process group. The
/// shell runs [`FUNCTION`]. Gives `None` if the shell is not installed, and in
/// each process that is not the test.
fn run_shell(
    filter: &str,
    name: &str,
    start: impl FnOnce(Command, &str) -> Command,
) -> Option<BackgroundRun> {
    let shell = installed(name)?;
    run_in_background(filter, testwait::EVENT_BOUND, || {
        let home = tempfile::tempdir().expect("make the home directory");
        for startup_file in [".bashrc", ".zshrc"] {
            fs::write(
                home.path().join(startup_file),
                format!("{FUNCTION}() {{ return {FUNCTION_STATUS}; }}\n"),
            )
            .expect("write the startup file");
        }
        let command = command_of(&shell, home.path());
        let status = start(command, FUNCTION).status().expect("start the shell");
        assert_eq!(status.code(), Some(FUNCTION_STATUS), "{status}");
    })
}

/// Makes the shell `name` the leader of a background process group, as
/// `<shell> -ic 'exit 0' &` does at a prompt. The shell keeps the terminal.
/// Gives `None` in the same cases as [`run_shell`].
fn run_shell_as_leader(filter: &str, name: &str) -> Option<BackgroundRun> {
    let shell = installed(name)?;
    run_in_background(filter, testwait::EVENT_BOUND, || {
        // The shell replaces the body, thus no code after it can remove a home
        // directory. The shell asks for the terminal before it reads a file.
        let command = command_of(&shell, Path::new("/nonexistent"));
        let error = shell_that_keeps_the_terminal(command, "exit 0").exec();
        panic!("start the shell: {error}");
    })
}

/// A command for `shell` with no input and with the startup files of `home`. Its
/// standard error is the terminal, because the bash 3.2 of macOS reaches the
/// terminal only through that stream. Each other shell opens `/dev/tty`.
fn command_of(shell: &Path, home: &Path) -> Command {
    let terminal = File::options()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .expect("the body has a terminal");
    let mut command = childenv::fixture_command(shell);
    command
        .env("HOME", home)
        .env("ZDOTDIR", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(terminal);
    command
}

/// The shell ran its function, nothing stopped, and the terminal kept its
/// foreground group.
fn assert_undisturbed(run: &BackgroundRun) {
    assert_eq!(run.ended, Ended::Exited(0), "{}", run.output);
    assert!(run.foreground_kept, "{}", run.output);
}

/// The shell stopped its whole process group.
fn assert_stopped(run: &BackgroundRun) {
    assert!(
        matches!(run.ended, Ended::Stopped(libc::SIGTTIN | libc::SIGTTOU)),
        "{:?}\n{}",
        run.ended,
        run.output
    );
}

#[test]
fn an_interactive_bash_leaves_the_terminal_alone() {
    if let Some(run) = run_shell(
        "detach::an_interactive_bash_leaves_the_terminal_alone",
        "bash",
        |command, script| interactive_shell(command, script),
    ) {
        assert_undisturbed(&run);
    }
}

#[test]
fn an_interactive_zsh_leaves_the_terminal_alone() {
    if let Some(run) = run_shell(
        "detach::an_interactive_zsh_leaves_the_terminal_alone",
        "zsh",
        |command, script| interactive_shell(command, script),
    ) {
        assert_undisturbed(&run);
    }
}

/// This test and the next three show the defect, thus they prove that
/// [`assert_undisturbed`] can fail for each shell.
#[test]
fn a_bash_that_keeps_the_terminal_stops_the_group_of_its_parent() {
    if let Some(run) = run_shell(
        "detach::a_bash_that_keeps_the_terminal_stops_the_group_of_its_parent",
        "bash",
        shell_that_keeps_the_terminal,
    ) {
        assert_stopped(&run);
    }
}

/// A zsh in the process group of its parent does not stop. It makes a group of
/// its own, and it gives the foreground to that group.
#[test]
fn a_zsh_that_keeps_the_terminal_takes_the_foreground() {
    if let Some(run) = run_shell(
        "detach::a_zsh_that_keeps_the_terminal_takes_the_foreground",
        "zsh",
        shell_that_keeps_the_terminal,
    ) {
        assert!(!run.foreground_kept, "{:?}\n{}", run.ended, run.output);
    }
}

#[test]
fn a_bash_that_leads_a_background_group_stops() {
    if let Some(run) =
        run_shell_as_leader("detach::a_bash_that_leads_a_background_group_stops", "bash")
    {
        assert_stopped(&run);
    }
}

#[test]
fn a_zsh_that_leads_a_background_group_stops() {
    if let Some(run) =
        run_shell_as_leader("detach::a_zsh_that_leads_a_background_group_stops", "zsh")
    {
        assert_stopped(&run);
    }
}

/// The first run is the proof that the second one says something: a child of the
/// same process that keeps its terminal can open it.
#[test]
fn a_detached_child_cannot_open_the_terminal() {
    let Some(run) = run_in_background(
        "detach::a_detached_child_cannot_open_the_terminal",
        testwait::EVENT_BOUND,
        || {
            let mut command = childenv::fixture_command("sh");
            command.arg("-c").arg(OPEN_THE_TERMINAL);
            let attached = command.status().expect("start sh");
            assert_eq!(attached.code(), Some(HAS_A_TERMINAL), "{attached}");

            detach_from_terminal(&mut command);
            let detached = command.status().expect("start sh");
            assert_eq!(detached.code(), Some(0), "{detached}");
        },
    ) else {
        return;
    };
    assert_eq!(run.ended, Ended::Exited(0), "{}", run.output);
}

/// `setsid` fails for a process that leads its process group already. Such a
/// child keeps the terminal, thus the spawn must fail, and not continue with no
/// message.
#[test]
fn a_child_that_cannot_leave_the_terminal_does_not_start() {
    let mut command = childenv::fixture_command("true");
    command.process_group(0);
    detach_from_terminal(&mut command);
    let error = command
        .status()
        .expect_err("a child that leads its process group cannot start a session");
    assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{error}");
}

/// The script is one argument, thus the shell gets each character of it.
#[test]
fn the_shell_gets_the_script_as_one_argument() {
    let script = "printf '%s' \"a  b\"; exit 0";
    let command = interactive_shell(childenv::fixture_command("bash"), script);
    let arguments: Vec<&OsStr> = command.get_args().collect();
    assert_eq!(arguments, ["-ic", script]);
}

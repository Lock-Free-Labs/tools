//! Tests of the launch of `crap` through an interactive shell.

use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use chf::app::Version;
use chf::launch::{exec, paste_command, script, shell_of, Shell};
use claude_transcript::SessionId;
use ttydetach::interactive_shell;
use wait_timeout::ChildExt;

const ID: &str = "4733ee2a-1ad6-4619-a01a-11840b8e1901";
const BOUND: Duration = testwait::EVENT_BOUND;
const FAKE_CRAP: &str = "crap() { printf '%s\\n' \"$@\" > \"$HOME/crap-args\"; printf '%s\\n' \"${CRAP_LAUNCHER-unset}\" > \"$HOME/crap-launcher\"; return 7; }\n";

fn id() -> SessionId {
    SessionId::parse(ID).expect("valid id")
}

fn shell(value: &str) -> Option<Shell> {
    shell_of(Some(OsStr::new(value)))
}

/// Run `<shell> -ic <script>` with a clean environment and with no terminal.
/// Give the status and stderr.
///
/// A shell that keeps the terminal of the person who types `cargo test` stops
/// that command, or it takes the foreground of the terminal.
fn run_shell(
    shell_name: &str,
    home: &Path,
    script_text: &str,
    extra_env: &[(&str, &str)],
) -> (Option<i32>, String) {
    let mut command = interactive_shell(childenv::fixture_command(shell_name), script_text);
    command
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("TERM", "dumb");
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn shell");
    let mut out = child.stdout.take().expect("stdout");
    let mut err = child.stderr.take().expect("stderr");
    let out_thread = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        text
    });
    let err_thread = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = err.read_to_string(&mut text);
        text
    });
    let status = child.wait_timeout(BOUND).expect("wait");
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the shell did not end in {BOUND:?}");
    };
    let _ = out_thread.join();
    let stderr = err_thread.join().expect("stderr thread");
    (status.code(), stderr)
}

fn run_bash(home: &Path, script_text: &str, extra_env: &[(&str, &str)]) -> (Option<i32>, String) {
    run_shell("bash", home, script_text, extra_env)
}

fn home_with(rc_name: &str, rc: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("tempdir");
    fs::write(home.path().join(rc_name), rc).expect("write rc");
    home
}

#[test]
fn shell_of_accepts_bash_and_zsh() {
    assert_eq!(shell("/bin/bash"), Some(Shell::Bash));
    assert_eq!(shell("/opt/homebrew/bin/bash"), Some(Shell::Bash));
    assert_eq!(shell("bash"), Some(Shell::Bash));
    assert_eq!(shell("/bin/zsh"), Some(Shell::Zsh));
    assert_eq!(shell("zsh"), Some(Shell::Zsh));
}

#[test]
fn shell_of_refuses_everything_else() {
    for value in [
        "/bin/sh",
        "/usr/bin/fish",
        "/bin/bashful",
        "/bin/zsh-5.9",
        "",
    ] {
        assert_eq!(shell(value), None, "value {value:?}");
    }
    assert_eq!(shell_of(None), None);
}

#[test]
fn paste_command_names_the_flags() {
    assert_eq!(
        paste_command(&id(), Version::Compacted),
        format!("crap --here '{ID}'")
    );
    assert_eq!(
        paste_command(&id(), Version::Expanded),
        format!("crap --here --expand '{ID}'")
    );
}

#[test]
fn exec_gives_back_the_error_of_a_missing_shell() {
    let error = exec(Path::new("/nonexistent/chf-test-shell"), "exit 0");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn compacted_calls_crap_with_here_and_passes_the_status() {
    let home = home_with(".bashrc", FAKE_CRAP);
    let (code, _) = run_bash(home.path(), &script(&id(), Version::Compacted), &[]);
    assert_eq!(code, Some(7));
    let args = fs::read_to_string(home.path().join("crap-args")).expect("crap-args");
    assert_eq!(args, format!("--here\n{ID}\n"));
}

#[test]
fn expanded_calls_crap_with_expand() {
    let home = home_with(".bashrc", FAKE_CRAP);
    let (code, _) = run_bash(home.path(), &script(&id(), Version::Expanded), &[]);
    assert_eq!(code, Some(7));
    let args = fs::read_to_string(home.path().join("crap-args")).expect("crap-args");
    assert_eq!(args, format!("--here\n--expand\n{ID}\n"));
}

#[test]
fn crap_launcher_reaches_the_function() {
    let home = home_with(".bashrc", FAKE_CRAP);
    run_bash(
        home.path(),
        &script(&id(), Version::Compacted),
        &[("CRAP_LAUNCHER", "c")],
    );
    let launcher = fs::read_to_string(home.path().join("crap-launcher")).expect("launcher");
    assert_eq!(launcher, "c\n");
}

#[test]
fn crap_launcher_is_unset_when_the_environment_has_none() {
    let home = home_with(".bashrc", FAKE_CRAP);
    run_bash(home.path(), &script(&id(), Version::Compacted), &[]);
    let launcher = fs::read_to_string(home.path().join("crap-launcher")).expect("launcher");
    assert_eq!(launcher, "unset\n");
}

#[test]
fn a_missing_function_gives_status_one_and_the_fix() {
    let home = home_with(".bashrc", "");
    let (code, stderr) = run_bash(home.path(), &script(&id(), Version::Compacted), &[]);
    assert_eq!(code, Some(1));
    assert!(
        stderr.contains("the crap shell function is not defined"),
        "stderr: {stderr}"
    );
    assert!(stderr.contains("crap --shell-setup"), "stderr: {stderr}");
    assert!(!home.path().join("crap-args").exists());
}

/// True if [`run_shell`] finds zsh. Else, writes the reason of the skip.
fn zsh_is_installed() -> bool {
    let installed = Path::new("/bin/zsh").exists() || Path::new("/usr/bin/zsh").exists();
    if !installed {
        eprintln!("note: zsh is not on /usr/bin:/bin, so this test does nothing");
    }
    installed
}

#[test]
fn zsh_calls_crap_with_here() {
    if !zsh_is_installed() {
        return;
    }
    let home = home_with(".zshrc", FAKE_CRAP);
    let (code, _) = run_shell("zsh", home.path(), &script(&id(), Version::Compacted), &[]);
    assert_eq!(code, Some(7));
    let args = fs::read_to_string(home.path().join("crap-args")).expect("crap-args");
    assert_eq!(args, format!("--here\n{ID}\n"));
}

/// Which shells reach the terminal of the person: none of the shells of these
/// tests, and the one shell that `chf` becomes.
#[cfg(unix)]
mod terminal {
    use gitscratch::testing::background::{run_in_background, Ended};
    use gitscratch::testing::pty::Pty;

    use super::{exec, home_with, run_shell, Path, BOUND};

    /// The exit status of [`OPEN_THE_TERMINAL`] for a shell with a terminal.
    const HAS_A_TERMINAL: i32 = 3;

    /// A script that exits with [`HAS_A_TERMINAL`] if it can open its terminal,
    /// and with 0 if it cannot. The open runs in a subshell, because a
    /// redirection that fails ends the shell that holds it.
    const OPEN_THE_TERMINAL: &str = "if ( exec 3<>/dev/tty ) 2>/dev/null; then exit 3; fi; exit 0";

    /// Marks the process that becomes the shell in
    /// [`exec_gives_the_terminal_to_the_shell`].
    const EXEC_MARKER: &str = "CHF_LAUNCH_EXEC";

    /// The width of the pseudo-terminal. No test here reads it.
    const COLUMNS: u16 = 80;

    /// Runs `shell_name` through [`run_shell`] in a process that has a terminal.
    fn assert_the_shell_has_no_terminal(filter: &str, shell_name: &str) {
        let Some(run) = run_in_background(filter, BOUND.saturating_mul(2), || {
            std::fs::File::open("/dev/tty").expect("the parent of the shell has a terminal");
            let home = home_with(".zshrc", "");
            let (code, stderr) = run_shell(shell_name, home.path(), OPEN_THE_TERMINAL, &[]);
            assert_eq!(code, Some(0), "{stderr}");
        }) else {
            return;
        };
        assert_eq!(run.ended, Ended::Exited(0), "{}", run.output);
        assert!(run.foreground_kept, "{}", run.output);
    }

    #[test]
    fn a_bash_of_these_tests_cannot_open_the_terminal() {
        assert_the_shell_has_no_terminal(
            "launch::terminal::a_bash_of_these_tests_cannot_open_the_terminal",
            "bash",
        );
    }

    #[test]
    fn a_zsh_of_these_tests_cannot_open_the_terminal() {
        if !super::zsh_is_installed() {
            return;
        }
        assert_the_shell_has_no_terminal(
            "launch::terminal::a_zsh_of_these_tests_cannot_open_the_terminal",
            "zsh",
        );
    }

    /// `chf` becomes the shell of the person, who then talks to Claude in it.
    /// Thus that shell must get the terminal.
    #[test]
    fn exec_gives_the_terminal_to_the_shell() {
        if std::env::var_os(EXEC_MARKER).is_some() {
            let error = exec(Path::new("/bin/bash"), OPEN_THE_TERMINAL);
            panic!("start the shell: {error}");
        }

        let home = home_with(".bashrc", "");
        let mut command =
            childenv::fixture_command(std::env::current_exe().expect("path of this test binary"));
        command
            .args([
                "launch::terminal::exec_gives_the_terminal_to_the_shell",
                "--exact",
                "--nocapture",
            ])
            .env(EXEC_MARKER, "1")
            .env("HOME", home.path());
        let output = Pty::open(COLUMNS).run_with_output_on_terminal(command);
        assert_eq!(
            output.status.code(),
            Some(HAS_A_TERMINAL),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
}

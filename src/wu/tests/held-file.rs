//! End-to-end test: wu reports a process that holds a file open.
//!
//! wu had no test. The Linux path was rewritten onto the procfs 0.17 API, and
//! nothing ran it. This test starts a child shell that holds a temporary file
//! open. It then runs the `wu` binary with `--json` on that file. It checks
//! that wu reports the pid of the child, the descriptor, and the path.
//!
//! The other tests read the table that wu prints for a person. They give wu a
//! file with a long name, because the width of the output decides if that name
//! stays on one line.
//!
//! The test runs on Linux (procfs) and on macOS (lsof). The holder needs
//! `/bin/sh`, so no other platform is in scope.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use gitscratch::testing::pty::Pty;
use tempfile::TempDir;
use unicode_width::UnicodeWidthStr;

/// Script of the holder. The shell opens the file named by its first argument
/// on descriptor 3. It then prints `ready`. Then it replaces itself with
/// `sleep`, which keeps the same pid and the same open descriptor. The 120
/// second sleep is the time bound: the holder stops on its own if the test
/// process dies. The path is an argument, never part of the script.
const HOLDER_SCRIPT: &str = r#"exec 3<"$1"; echo ready; exec sleep 120"#;

/// Line that the holder prints after it opened the file.
const READY_LINE: &str = "ready";

/// Descriptor that wu reports on Linux. procfs gives the descriptor number.
#[cfg(target_os = "linux")]
const EXPECTED_DESCRIPTOR: &str = "3";

/// Descriptor that wu reports on macOS. lsof gives the descriptor number and
/// the access mode. The mode is `r` for a read-only descriptor.
#[cfg(target_os = "macos")]
const EXPECTED_DESCRIPTOR: &str = "3r";

/// A file name that is longer than [`NARROW`].
const LONG_NAME: &str =
    "a-file-name-that-is-longer-than-the-narrow-terminal-of-these-tests-0123456789.txt";

/// The width of a terminal that cannot show [`LONG_NAME`] on one line.
const NARROW: u16 = 60;

/// The variable that states the width of the output, in columns.
const WIDTH_VARIABLE: &str = "COLUMNS";

/// A running holder process. The `Drop` implementation kills the child and
/// waits for it. A failed assertion thus does not leave the child running.
struct Holder {
    child: Child,
}

impl Holder {
    /// Starts a shell that holds `path` open on descriptor 3. Returns after
    /// the shell printed `ready`, which means the descriptor is open.
    fn start(path: &Path) -> Self {
        let mut child = childenv::fixture_command("/bin/sh")
            .arg("-c")
            .arg(HOLDER_SCRIPT)
            .arg("wu-holder")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the holder must start");
        let stdout = child.stdout.take().expect("the holder stdout is piped");
        let holder = Self { child };
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("the holder must print one line");
        assert_eq!(line.trim_end(), READY_LINE, "the holder must report ready");
        holder
    }

    /// Process id of the holder.
    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        // The holder can be dead already. Both calls can fail without harm.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn wu_reports_the_process_that_holds_a_file_open() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let held = dir.path().join("held");
    std::fs::write(&held, b"some bytes").expect("the held file must be written");

    let holder = Holder::start(&held);

    let output = childenv::fixture_command(env!("CARGO_BIN_EXE_wu"))
        .arg("--json")
        .arg(&held)
        .output()
        .expect("wu must run");
    assert!(
        output.status.success(),
        "wu failed, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("wu must print JSON");
    let entry = report
        .as_array()
        .expect("the report is a JSON array")
        .iter()
        .find(|entry| entry["pid"].as_u64() == Some(u64::from(holder.pid())))
        .unwrap_or_else(|| {
            panic!(
                "wu did not report pid {}, stdout: {}",
                holder.pid(),
                String::from_utf8_lossy(&output.stdout)
            )
        });

    // Compare the file name only. lsof prints /private/var/... for /var/...
    let reported_path = entry["file_path"].as_str().expect("file_path is a string");
    assert_eq!(
        Path::new(reported_path).file_name(),
        held.file_name(),
        "wu reported another path: {entry}"
    );
    assert_eq!(
        entry["file_descriptor"].as_str(),
        Some(EXPECTED_DESCRIPTOR),
        "wu reported another descriptor: {entry}"
    );
}

/// Starts a holder of a new file named [`LONG_NAME`].
///
/// Gives the directory of the file, the path of the file, and the holder. The
/// file stays until the caller drops the directory.
fn hold_long_name() -> (TempDir, PathBuf, Holder) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let held = dir.path().join(LONG_NAME);
    std::fs::write(&held, b"some bytes").expect("the held file must be written");
    let holder = Holder::start(&held);
    (dir, held, holder)
}

/// Gives the command that prints the table for `held`.
///
/// The command states no width, because the shell of the person who runs the
/// tests can export one.
fn wu_table(held: &Path) -> Command {
    let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_wu"));
    command.arg(held).env_remove(WIDTH_VARIABLE);
    command
}

/// Runs `command` with its output in a pipe, and gives that output.
///
/// The controlling terminal has [`NARROW`] columns. A wu that measures that
/// terminal thus wraps the table.
fn run_in_a_pipe_of_a_narrow_terminal(mut command: Command) -> String {
    let terminal = Pty::open(NARROW);
    terminal.give_as_controlling_terminal(&mut command);
    let output = command.output().expect("wu must run");
    String::from_utf8(output.stdout).expect("wu must print UTF-8")
}

/// Tells if one line of `table` holds the pid of `holder` and all of
/// [`LONG_NAME`].
fn holds_the_row_on_one_line(table: &str, holder: &Holder) -> bool {
    let pid = holder.pid().to_string();
    table
        .lines()
        .any(|line| line.contains(&pid) && line.contains(LONG_NAME))
}

/// The terminal of the person can be narrow, but a pipe has no width. Each
/// process thus stays on one line, and `wu file | grep name` finds it.
#[test]
fn wu_keeps_a_long_path_on_one_line_in_a_pipe() {
    let (_dir, held, holder) = hold_long_name();

    let stdout = run_in_a_pipe_of_a_narrow_terminal(wu_table(&held));

    assert!(
        holds_the_row_on_one_line(&stdout, &holder),
        "no line holds the pid {} and the whole file name:\n{stdout}",
        holder.pid()
    );
}

/// `COLUMNS` states a width only when it holds a number from 1 to 65535. A pipe
/// with a different value thus has no width, as a pipe with no `COLUMNS`.
#[test]
fn wu_keeps_a_long_path_on_one_line_in_a_pipe_when_columns_states_no_width() {
    let (_dir, held, holder) = hold_long_name();

    for value in ["", "0", "wide", "70000"] {
        let mut command = wu_table(&held);
        command.env(WIDTH_VARIABLE, value);
        let stdout = run_in_a_pipe_of_a_narrow_terminal(command);

        assert!(
            holds_the_row_on_one_line(&stdout, &holder),
            "with {WIDTH_VARIABLE}={value:?}, no line holds the pid {} and the whole file \
             name:\n{stdout}",
            holder.pid()
        );
    }
}

/// Gives the text of the last column, with the parts of a wrapped value joined.
fn file_column(table: &str) -> String {
    table
        .lines()
        .filter_map(|line| line.rsplit_once('┆'))
        .map(|(_, cell)| cell.trim_matches(['│', ' ']))
        .collect()
}

/// Fails when a line of `table` is wider than [`NARROW`], or when the file
/// column does not hold all of [`LONG_NAME`].
fn assert_fits_in_narrow(table: &str) {
    let widest = table.lines().map(UnicodeWidthStr::width).max();
    assert!(
        widest.is_some_and(|widest| widest <= usize::from(NARROW)),
        "a line is wider than {NARROW} columns:\n{table}"
    );
    assert!(
        file_column(table).contains(LONG_NAME),
        "the file column does not hold the whole name:\n{table}"
    );
}

#[test]
fn wu_wraps_a_long_path_at_the_width_of_the_terminal() {
    let (_dir, held, _holder) = hold_long_name();

    let output = Pty::open(NARROW).run_with_stdout_on_terminal(wu_table(&held));

    let stdout = String::from_utf8(output.stdout).expect("wu must print UTF-8");
    assert_fits_in_narrow(&stdout);
}

/// A wrapper such as `viddy` holds the terminal and gives wu a pipe. It states
/// the width in `COLUMNS`.
#[test]
fn wu_wraps_a_long_path_at_a_stated_width_in_a_pipe() {
    let (_dir, held, _holder) = hold_long_name();

    let output = wu_table(&held)
        .env(WIDTH_VARIABLE, NARROW.to_string())
        .output()
        .expect("wu must run");

    let stdout = String::from_utf8(output.stdout).expect("wu must print UTF-8");
    assert_fits_in_narrow(&stdout);
}

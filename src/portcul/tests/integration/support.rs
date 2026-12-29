//! What the test files of this target share.

use std::process::{Command, Stdio};

/// The name of each column of the table, in order.
const COLUMNS: [&str; 5] = ["Port", "Proto", "PID", "Process", "Address"];

/// Gives the command that runs `portcul` with `arguments` and an empty standard
/// input.
///
/// An empty answer cancels `portcul kill`, thus no run sends a signal.
pub fn portcul(arguments: &[&str]) -> Command {
    let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_portcul"));
    command.args(arguments).stdin(Stdio::null());
    command
}

/// Runs `portcul` with `arguments`, and gives its standard output.
pub fn stdout_of(arguments: &[&str]) -> String {
    let output = portcul(arguments).output().expect("run portcul");
    String::from_utf8(output.stdout).expect("the output is UTF-8")
}

/// The values of one row of the table that a test reads.
pub struct Row {
    /// The number of the port.
    pub port: String,
    /// The protocol of the port.
    pub protocol: String,
    /// The address, with no port.
    pub address: String,
}

/// Gives the rows below the header of `table`.
///
/// A process name can hold a space, thus the function reads the address from the
/// end of the row.
///
/// # Panics
///
/// Panics when the first line of `table` is not the header, or when a row has too
/// few values.
pub fn rows_of(table: &str) -> Vec<Row> {
    let mut lines = table.lines();
    let header: Vec<&str> = lines.next().unwrap_or("").split_whitespace().collect();
    assert_eq!(
        header, COLUMNS,
        "the first line is not the header:\n{table}"
    );
    lines
        .map(|line| {
            let values: Vec<&str> = line.split_whitespace().collect();
            let [port, protocol, _pid, .., address] = values[..] else {
                panic!("the row {line:?} has too few values:\n{table}");
            };
            Row {
                port: port.to_string(),
                protocol: protocol.to_string(),
                address: address.to_string(),
            }
        })
        .collect()
}

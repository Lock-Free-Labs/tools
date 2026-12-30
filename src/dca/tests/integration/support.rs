//! The run of the real binary.

use std::process::Output;

/// Runs `dca` with `arguments` and gives its output.
pub fn dca(arguments: &[&str]) -> Output {
    childenv::fixture_command(env!("CARGO_BIN_EXE_dca"))
        .args(arguments)
        .output()
        .expect("dca starts")
}

/// The text of one output stream, without color. The check list sets
/// `CLICOLOR_FORCE=1`, thus clap colors its errors in a pipe too.
pub fn plain(stream: &[u8]) -> String {
    testcolor::strip_ansi(&String::from_utf8_lossy(stream))
}

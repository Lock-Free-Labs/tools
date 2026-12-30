//! `seessd` ("see SSD"): the SMART values and the write rate of 1 to 3 NVMe disks of a
//! Linux host.

#![deny(unsafe_code, clippy::print_stdout, clippy::print_stderr)]
#![deny(clippy::indexing_slicing)]

#[cfg(target_os = "linux")]
mod admin;
mod disks;
#[cfg(test)]
mod fixture;
mod frame;
mod history;
mod poll;
mod smart;
mod units;

use buildinfo::version_string;
use clap::Parser;

/// Shows the SMART values and the write rate of 1 to 3 NVMe disks.
#[derive(Debug, Parser)]
#[command(name = "seessd", version = version_string!())]
struct Cli {}

fn main() {
    Cli::parse();
}

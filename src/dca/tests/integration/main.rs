//! The integration tests of `dca`, in one binary.

#![forbid(unsafe_code)]
#![deny(clippy::print_stdout, clippy::print_stderr)]

mod cli;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod live;
#[cfg(not(target_os = "linux"))]
mod not_linux;
mod support;

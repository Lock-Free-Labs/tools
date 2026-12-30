//! The integration tests of `dca`, in one binary.

#![forbid(unsafe_code)]

mod cli;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod not_linux;
mod support;

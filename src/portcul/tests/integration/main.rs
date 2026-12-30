//! The integration tests of `portcul`, in one binary.

#![allow(
    clippy::indexing_slicing,
    reason = "a panic in a test helper is a failed test"
)]

mod default_mode;
mod list;
mod protocols;
mod support;

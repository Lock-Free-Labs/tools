//! The integration tests of `crap`, in one test binary.
//!
//! The tests of all modules run as threads of one process, thus no test changes
//! the environment or the directory of that process. See "Test Targets" in
//! CLAUDE.md.

#![allow(
    clippy::indexing_slicing,
    reason = "a panic in a test helper is a failed test"
)]

mod backups;
mod common;
mod cross_user;
mod expand;
mod fork_log;
mod here_new_id;
mod metadata_only;

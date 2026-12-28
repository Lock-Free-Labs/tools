//! The integration tests of `vpn-tunnel`, in one test binary.
//!
//! Each test starts the real binary against a fake `op` and a fake `docker`.
//! The tests of all modules run as threads of one process, thus no test changes
//! the environment or the directory of that process. See "Test Targets" in
//! CLAUDE.md.

mod cache;
mod compose_file;
mod generate;
mod older_directory;
mod restart;
mod scripts;
mod start_turn;
mod support;
mod up;
mod with_no_key;

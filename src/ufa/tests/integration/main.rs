//! The integration tests of `ufa`, in one test binary.
//!
//! Each file in `tests/` is one more link with a copy of each dependency, thus
//! each test file is a module here. The guard `repo_guards::test_targets`
//! refuses a second test target, and a file here that has no `mod` line.
//!
//! The tests of all modules run as threads of one process, thus no test changes
//! the environment or the directory of that process.
#![warn(clippy::unused_async)]
#![deny(clippy::print_stdout)]

mod config_check;
mod sort;
mod support;

//! The integration tests of `gitrdun`, in one test binary.
//!
//! The tests of all modules run as threads of one process, thus no test changes
//! the environment or the directory of that process. See "Test Targets" in
//! CLAUDE.md.

mod cancel;
mod commit_set;
mod current_branch;
mod filters;
mod interface;
mod library;
mod report;
mod rows;
mod start;
mod support;
mod vendored_libgit2;

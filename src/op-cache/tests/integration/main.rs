//! The integration tests of `op-cache`, in one test binary.
//!
//! The tests of all modules run as threads of one process, thus no test changes
//! the environment or the directory of that process. See "Test Targets" in
//! CLAUDE.md.

mod audit_trail;
mod hostile_git_environment;
mod show;

/// The name of the cache file at the root of a repository.
const CACHE_FILENAME: &str = ".op-cache.json";

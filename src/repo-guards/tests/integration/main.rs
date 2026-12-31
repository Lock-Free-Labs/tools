//! The tests of the guards of this repository, in one test binary.
//!
//! Each file in `tests/` is one more link with a copy of each dependency, thus
//! each test file is a module here. The guard `repo_guards::test_targets`
//! refuses a second test target, and a file here that has no `mod` line.
//!
//! The tests of all modules run as threads of one process, thus no test changes
//! the environment or the directory of that process.

#![allow(
    clippy::indexing_slicing,
    reason = "a panic in a test helper is a failed test"
)]

mod alternate_screen;
mod arboard_ban;
mod audit_ignore_list;
mod blockdev_wall;
mod build_scripts;
mod bundled_c;
mod chrono_format_ban;
mod ci_triggers;
mod clippy_superset;
mod dependency_wall;
mod dev_profile;
mod doc_links;
mod doc_placement;
mod duration_wall;
mod git_env_sweep;
mod gix_open_ban;
mod interactive_shell;
mod jiff_format_ban;
mod jiff_move;
mod kani_harnesses;
mod library_users;
mod liveframe_wall;
mod manifest_dir_read;
mod meminfo_wall;
mod op_wall;
mod pre_commit_hook;
mod setsid_ban;
mod sparkline_wall;
mod stop_signal_ban;
mod support;
mod swt_check_ignored;
mod target_lint_parity;
mod test_targets;
mod tool_index_coverage;
mod trippy_wall;
mod verus_crates;
mod wait_bounds;
mod workspace_lint_inheritance;
mod zellij_install;

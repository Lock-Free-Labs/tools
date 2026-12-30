//! The integration tests of `ic`, in one test binary.
//!
//! The tests of all modules run as threads of one process, thus no test changes
//! the environment or the directory of that process. See "Test Targets" in
//! CLAUDE.md.

#![allow(
    clippy::indexing_slicing,
    reason = "a panic in a test helper is a failed test"
)]

mod cell_size;
mod common;
mod controlling_terminal;
mod cursor_contract;
mod diff;
mod emit_rgba;
mod kitty_refusal;
mod mosh_budget;
mod protocol_override;
mod video_frames;
mod will_display;

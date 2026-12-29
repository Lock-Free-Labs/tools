//! The kernels of this workspace that Verus proves.
//!
//! [Verus](https://github.com/verus-lang/verus) proves the spec of a function
//! for each input, with an SMT solver. Each kernel here is the code that runs in
//! production: the crate that owns the job calls it, and holds no second copy.
//! Plain cargo builds this crate as each other crate, and the `verus!` macro then
//! removes the specs and the proofs.
//!
//! `scripts/rust-checks.sh --only-verus` runs the proofs. `CLAUDE.md`, "Verus
//! Proofs", gives the rules of a kernel.
//!
//! A kernel takes and gives plain types, such as `&[char]` and `usize`. The crate
//! that calls it converts at its edge. The modules are public, because the spec of
//! a kernel is its contract.

pub mod kitty;
pub mod line_bytes;
pub mod ring;
pub mod shell_word;

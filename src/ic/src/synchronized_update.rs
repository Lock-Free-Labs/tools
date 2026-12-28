//! Synchronized output: one update that a terminal shows as a whole.
//!
//! A terminal, or a multiplexer such as Zellij, can render its screen at each
//! moment, also in the middle of a frame. The user then sees a cleared row or
//! a half picture, and a video flickers. The DEC private mode 2026 tells the
//! terminal to hold its render until the end of the update. A terminal that
//! does not know the mode ignores it.
//!
//! The [specification](https://gist.github.com/christianparpart/d8a62cc1ab659194571ec70e28dd4bdf)
//! names the two marks.

use std::io::Write;

use anyhow::{Context, Result};

/// The mark that starts a synchronized update (BSU).
const BEGIN: &[u8] = b"\x1b[?2026h";

/// The mark that ends a synchronized update (ESU).
const END: &[u8] = b"\x1b[?2026l";

/// Write what `compose` gives as one synchronized update.
///
/// # Arguments
/// * `out` - The terminal.
/// * `compose` - Writes the content of the update.
///
/// # Errors
/// The error of `compose`, or the error of the write.
pub fn write_synchronized_update<W: Write>(
    out: &mut W,
    compose: impl FnOnce(&mut W) -> Result<()>,
) -> Result<()> {
    out.write_all(BEGIN)
        .context("Failed to start the update of the screen")?;
    compose(out)?;
    out.write_all(END)
        .and_then(|()| out.flush())
        .context("Failed to end the update of the screen")
}

//! The byte state of a splitter that cuts a stream into raw lines.

use vstd::prelude::*;

verus! {

/// The byte that ends a line.
pub const LF: u8 = 0x0a;

/// The byte that sends the cursor to column zero.
pub const CR: u8 = 0x0d;

/// The bytes of one stream that wait for the end of their line.
pub struct LineBytes {
    /// The bytes of the line that is not complete.
    partial: Vec<u8>,
    /// True when the last byte was a [`CR`]. The next byte tells its meaning:
    /// `\r\n` is one end of a line, and a bare `\r` is a redraw of the line.
    pending_cr: bool,
}

impl Default for LineBytes {
    /// A state that holds no byte.
    fn default() -> (empty: LineBytes) {
        LineBytes { partial: Vec::new(), pending_cr: false }
    }
}

impl LineBytes {
    /// Reads one chunk of the stream, and gives each raw line that it completes.
    ///
    /// A raw line has no `\r` and no `\n`. A bare `\r` drops the bytes before it,
    /// because the program draws over them.
    pub fn feed(&mut self, chunk: &[u8]) -> (lines: Vec<Vec<u8>>) {
        let mut partial = self.take_partial();
        let mut pending_cr = self.pending_cr;
        let mut lines: Vec<Vec<u8>> = Vec::new();
        for byte in chunk.iter() {
            let byte = *byte;
            if pending_cr && byte != LF {
                partial.clear();
            }
            pending_cr = byte == CR;
            if byte == LF {
                lines.push(partial);
                partial = Vec::new();
            } else if byte != CR {
                partial.push(byte);
            }
        }
        self.partial = partial;
        self.pending_cr = pending_cr;
        lines
    }

    /// Takes the bytes of the line that is not complete out of the state.
    ///
    /// A [`CR`] that waits for its next byte continues to wait.
    pub fn take_partial(&mut self) -> (partial: Vec<u8>) {
        let mut partial = Vec::new();
        core::mem::swap(&mut partial, &mut self.partial);
        partial
    }
}

} // verus!

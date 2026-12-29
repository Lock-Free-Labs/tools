//! The payload budget of a transmission of the Kitty graphics protocol.
//!
//! Verus proves that [`kitty_payload_budget`] gives the largest payload that
//! fits, for each `usize`. It also refuses arithmetic that can overflow, thus the
//! function does not panic at `usize::MAX`.

use vstd::prelude::*;

verus! {

/// The number of base64 characters that one Kitty graphics command carries.
///
/// The protocol limits the size of one command, and the documentation of Kitty
/// names 4096 as the size that a client sends. A larger chunk risks a renderer
/// that drops the command, and a smaller chunk only adds escape sequences
/// around the same pixels.
pub const KITTY_CHUNK_SIZE: usize = 4096;

/// The characters that one Kitty command puts around one chunk of the payload.
///
/// A command after the first one carries `ESC _ G m = 1 ;` in front of its
/// chunk and `ESC \` behind it. The first part is seven characters and the
/// second is two, which makes nine. The last command of a transmission carries
/// `m=0` in place of `m=1`, and that is the same nine characters.
///
/// [`kitty_payload_budget`] counts nine for every chunk, the first one included.
/// The first command carries the header where a later command carries `ESC _ G`.
/// Beyond that header the first command carries `, m = 1 ;` and the terminator,
/// which is seven characters. `PayloadBudget::CONTROL_BLOCK_ROOM` of `termgfx`
/// covers the header, so the nine characters counted for the first chunk cover
/// those seven. The overcount is two characters. Two base64 characters carry
/// under one pixel of the picture, and one rule for every chunk is worth that.
pub const KITTY_CHUNK_FRAMING: usize = 9;

/// The characters of a payload together with the framing of each of its chunks.
/// The last chunk counts as a chunk also when it is not full.
pub open spec fn with_framing(payload: int) -> int {
    payload + KITTY_CHUNK_FRAMING * ((payload + KITTY_CHUNK_SIZE - 1) / KITTY_CHUNK_SIZE as int)
}

/// The characters of payload that leave room for the framing of every chunk in
/// a budget of `characters`.
///
/// A payload of [`KITTY_CHUNK_SIZE`] characters or fewer goes out in one
/// command, thus a budget at or under that size comes back unchanged. A larger
/// budget gives the largest payload that fits together with the framing of its
/// chunks. A whole chunk costs its own characters and its framing together, so
/// the whole chunks divide out, and what is left holds one more chunk that pays
/// its framing first.
#[must_use]
pub const fn kitty_payload_budget(characters: usize) -> (payload: usize)
    ensures
        characters <= KITTY_CHUNK_SIZE ==> payload == characters,
        characters > KITTY_CHUNK_SIZE ==> with_framing(payload as int) <= characters,
        characters > KITTY_CHUNK_SIZE ==> forall|larger: int|
            larger > payload ==> #[trigger] with_framing(larger) > characters,
{
    if characters <= KITTY_CHUNK_SIZE {
        return characters;
    }
    let chunk_and_framing = KITTY_CHUNK_SIZE + KITTY_CHUNK_FRAMING;
    let whole_chunks = characters / chunk_and_framing;
    let rest = characters - whole_chunks * chunk_and_framing;

    whole_chunks * KITTY_CHUNK_SIZE + rest.saturating_sub(KITTY_CHUNK_FRAMING)
}

} // verus!

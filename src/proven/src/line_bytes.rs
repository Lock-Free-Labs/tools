//! The byte state of a splitter that cuts a stream into raw lines.
//!
//! [`split`] is the spec of the splitter: it reads a stream one byte at a time.
//! Verus proves that [`LineBytes::feed`] agrees with it for each state and each
//! chunk. The lemmas then prove the rules that a caller needs, for each stream:
//! [`two_chunks_split_as_one`], and [`a_bare_cr_drops_the_partial_line`].

use vstd::prelude::*;

verus! {

/// The byte that ends a line.
pub const LF: u8 = 0x0a;

/// The byte that sends the cursor to column zero.
pub const CR: u8 = 0x0d;

/// The value of a [`LineBytes`], for the specs.
pub ghost struct Unfinished {
    /// The bytes of the line that is not complete.
    pub partial: Seq<u8>,
    /// True when the last byte was a [`CR`].
    pub pending_cr: bool,
}

/// The state that holds no byte.
pub open spec fn nothing() -> Unfinished {
    Unfinished { partial: Seq::empty(), pending_cr: false }
}

/// The state after `byte`, and the raw line that `byte` completes, if any.
pub open spec fn next_byte(state: Unfinished, byte: u8) -> (Unfinished, Seq<Seq<u8>>) {
    let kept = if state.pending_cr && byte != LF {
        Seq::empty()
    } else {
        state.partial
    };
    if byte == LF {
        (nothing(), seq![kept])
    } else if byte == CR {
        (Unfinished { partial: kept, pending_cr: true }, Seq::empty())
    } else {
        (Unfinished { partial: kept.push(byte), pending_cr: false }, Seq::empty())
    }
}

/// The state after all of `bytes`, and each raw line that they complete.
pub open spec fn split(state: Unfinished, bytes: Seq<u8>) -> (Unfinished, Seq<Seq<u8>>)
    decreases bytes.len(),
{
    if bytes.len() == 0 {
        (state, Seq::empty())
    } else {
        let (before, lines) = split(state, bytes.drop_last());
        let (after, more) = next_byte(before, bytes.last());
        (after, lines + more)
    }
}

/// True when `line` has no `\r` and no `\n`.
pub open spec fn has_no_terminator(line: Seq<u8>) -> bool {
    forall|i: int| 0 <= i < line.len() ==> line[i] != LF && line[i] != CR
}

/// The bytes of each line of `lines`.
pub open spec fn bytes_of(lines: Seq<Vec<u8>>) -> Seq<Seq<u8>> {
    lines.map_values(|line: Vec<u8>| line@)
}

/// Two chunks give the same lines and the same state as one chunk that holds
/// the bytes of the two.
pub proof fn two_chunks_split_as_one(state: Unfinished, a: Seq<u8>, b: Seq<u8>)
    ensures
        split(state, a + b) == ({
            let (between, first) = split(state, a);
            let (after, second) = split(between, b);
            (after, first + second)
        }),
    decreases b.len(),
{
    let (between, first) = split(state, a);
    if b.len() == 0 {
        assert(a + b =~= a);
        assert(first + Seq::<Seq<u8>>::empty() =~= first);
    } else {
        two_chunks_split_as_one(state, a, b.drop_last());
        assert((a + b).drop_last() =~= a + b.drop_last());
        let (before, second) = split(between, b.drop_last());
        let (_, more) = next_byte(before, b.last());
        assert((first + second) + more =~= first + (second + more));
    }
}

/// After a bare `\r`, the splitter continues as if it never got the partial line.
pub proof fn a_bare_cr_drops_the_partial_line(state: Unfinished, next: u8)
    requires
        next != LF,
    ensures
        split(state, seq![CR, next]) == split(nothing(), seq![next]),
{
    reveal_with_fuel(split, 3);
    assert(seq![CR, next].drop_last() =~= seq![CR]);
    assert(seq![CR].drop_last() =~= Seq::empty());
    assert(seq![next].drop_last() =~= Seq::empty());
}

/// The bytes of one stream that wait for the end of their line.
pub struct LineBytes {
    /// The bytes of the line that is not complete.
    partial: Vec<u8>,
    /// True when the last byte was a [`CR`]. The next byte tells its meaning:
    /// `\r\n` is one end of a line, and a bare `\r` is a redraw of the line.
    pending_cr: bool,
}

impl View for LineBytes {
    type V = Unfinished;

    closed spec fn view(&self) -> Unfinished {
        Unfinished { partial: self.partial@, pending_cr: self.pending_cr }
    }
}

impl Default for LineBytes {
    /// A state that holds no byte.
    fn default() -> (empty: LineBytes)
        ensures
            empty@ == nothing(),
    {
        LineBytes { partial: Vec::new(), pending_cr: false }
    }
}

impl LineBytes {
    /// The line that is not complete never holds the end of a line.
    #[verifier::type_invariant]
    closed spec fn partial_has_no_terminator(self) -> bool {
        has_no_terminator(self.partial@)
    }

    /// Reads one chunk of the stream, and gives each raw line that it completes.
    ///
    /// A raw line has no `\r` and no `\n`. A bare `\r` drops the bytes before it,
    /// because the program draws over them.
    pub fn feed(&mut self, chunk: &[u8]) -> (lines: Vec<Vec<u8>>)
        ensures
            (final(self)@, bytes_of(lines@)) == split(old(self)@, chunk@),
            forall|i: int| 0 <= i < lines@.len() ==> has_no_terminator(#[trigger] lines@[i]@),
    {
        let mut partial = self.take_partial();
        let mut pending_cr = self.pending_cr;
        let mut lines: Vec<Vec<u8>> = Vec::new();
        assert(bytes_of(lines@) =~= Seq::empty());
        assert(chunk@.take(0) =~= Seq::empty());
        for byte in read: chunk.iter()
            invariant
                (Unfinished { partial: partial@, pending_cr }, bytes_of(lines@)) == split(
                    old(self)@,
                    chunk@.take(read.index@),
                ),
                has_no_terminator(partial@),
                forall|i: int| 0 <= i < lines@.len() ==> has_no_terminator(#[trigger] lines@[i]@),
        {
            let byte = *byte;
            let ghost before = bytes_of(lines@);
            assert(chunk@.take(read.index@ + 1).drop_last() =~= chunk@.take(read.index@));
            if pending_cr && byte != LF {
                partial.clear();
            }
            pending_cr = byte == CR;
            if byte == LF {
                lines.push(partial);
                partial = Vec::new();
                assert(bytes_of(lines@) =~= before + seq![lines@.last()@]);
            } else {
                assert(before =~= before + Seq::<Seq<u8>>::empty());
                if byte != CR {
                    partial.push(byte);
                }
            }
        }
        assert(chunk@.take(chunk@.len() as int) =~= chunk@);
        self.partial = partial;
        self.pending_cr = pending_cr;
        lines
    }

    /// Takes the bytes of the line that is not complete out of the state.
    ///
    /// A [`CR`] that waits for its next byte continues to wait.
    pub fn take_partial(&mut self) -> (partial: Vec<u8>)
        ensures
            partial@ == old(self)@.partial,
            has_no_terminator(partial@),
            final(self)@ == (Unfinished { partial: Seq::empty(), ..old(self)@ }),
    {
        proof {
            use_type_invariant(&*self);
        }
        let mut partial = Vec::new();
        core::mem::swap(&mut partial, &mut self.partial);
        partial
    }
}

} // verus!

//! Kani proofs of the grid invariant: `process_output` does not panic, and
//! [`TerminalState::grid_invariant`] is true after it.
//!
//! # The three layers of the proof
//!
//! One harness with all of the real code did not end in 9 minutes for a grid of 3 by
//! 3, because each write of a cell at a symbolic place is expensive. Thus the proof
//! has three layers. A stub that does nothing replaces the layer below:
//!
//! 1. **The parser.** Each of the harnesses 1 to 4 gives bytes to `process_output`,
//!    and it does a check of the invariant after them. The *cell writers* have stubs.
//!    They are the methods that change the cells of more than one character.
//! 2. **The cell writers.** [`each_cell_writer_changes_only_cells`] proves that such a
//!    method does not panic, and that it keeps the size of the grid and each value of
//!    [`place`]. The functions that take only a slice have stubs.
//! 3. **The slices.** Each function that takes a slice has a harness of its own. It
//!    gets `&mut [T]`, thus it cannot change the size of the grid or a different
//!    field. The two shift functions are generic, thus they can only swap items.
//!
//! A stub writes no cell, thus the cells of a harness say nothing about the real
//! cells. Two stubs make each content possible: [`any_continuation`] and
//! [`any_width`].
//!
//! # The start states
//!
//! [`any_state`] gives each state that obeys the invariant. Thus the proof is an
//! induction: input that keeps the invariant from each such state also keeps it after
//! each number of repetitions.
//!
//! # What the proofs assume
//!
//! - [`first_byte`] does the same job as `memchr::memchr`. No proof compares the two.
//! - A grid has at most [`SIDE`] rows and [`SIDE`] columns.
//! - The pen and the colors have the values of a new terminal. No code that moves the
//!   cursor or that indexes the grid reads them. The line drawing set is off. Each of
//!   its glyphs takes one cell, as the letter that it replaces does.
//! - The input has one of the forms of the harnesses. Parameters of 3 or more digits,
//!   a different count of parameters, intermediates, and OSC and DCS strings have no
//!   proof. `CSI T` scrolls only when it has one parameter, thus no harness scrolls
//!   with it. `CSI ^` runs the same code.

#![expect(
    dead_code,
    reason = "only the attribute `kani::stub` uses a stub, and the lint does not see it"
)]

use super::*;
// The standard library of Kani has a private crate `memchr` too, and the path of a
// stub finds that one first. The alias names the crate that `vte` calls.
#[expect(
    unused_imports,
    reason = "only the attribute `kani::stub` uses the alias, and the lint does not see it"
)]
use ::memchr as vte_memchr;

/// The largest width and the largest height of a grid, as issue #963 asks. Four
/// columns hold a wide pair with a cell on each side. Four rows hold a scrolling
/// region of two rows with a row above it and a row below it.
const SIDE: usize = 4;

/// Stands for one digit in a text for `process_output`.
///
/// A text with symbolic bytes makes CBMC run each state of the parser for each
/// byte, and no such run ended. Thus a text holds a slot, which is a character of
/// the private use area. [`feed_slot`] gives the parser one of the bytes that the
/// slot stands for, each in a branch of its own.
const DIGIT: char = '\u{e000}';
/// Stands for one digit, or for nothing.
const OPTIONAL_DIGIT: char = '\u{e001}';
/// Stands for a first parameter of 0 to 2 digits, with the `;` after it.
const FIRST_PARAMETER: char = '\u{e002}';
/// Stands for the final byte of a sequence that moves the cursor (`H`) or sets the
/// scrolling region (`r`). `H` reaches each cell, thus the other moves reach no
/// other state.
const PLACE: char = '\u{e003}';
/// Stands for each final byte of a CSI sequence, 0x40 to 0x7E.
const FINAL: char = '\u{e004}';
/// Stands for a letter (1 cell), a wide character (2 cells), or a combining
/// character (0 cells).
const PRINTED: char = '\u{e005}';
/// Stands for a C0 byte or an escape of two bytes that moves the cursor, scrolls,
/// or uses the save slot.
const CONTROL: char = '\u{e006}';

/// Gives one of the lists of characters to the parser. Each character is its UTF-8
/// form.
///
/// The last branch has no condition. With a condition, CBMC also keeps the path on
/// which no branch ran, and the parser then has two states in place of one.
macro_rules! feed_one_of {
    ($state:ident, $parser:ident, [$($last:literal)+] $(, [$($ch:literal)+])*) => {{
        let choice: u8 = kani::any();
        let mut index = 0_u8;
        $(
            index += 1;
            if choice == index {
                $($state.feed_bytes($parser, $ch);)+
                return;
            }
        )*
        let _ = index;
        $($state.feed_bytes($parser, $last);)+
    }};
}

/// Gives each digit to the parser.
fn feed_digit(state: &mut TerminalState, parser: &mut Parser) {
    feed_one_of!(
        state,
        parser,
        [b"0"],
        [b"1"],
        [b"2"],
        [b"3"],
        [b"4"],
        [b"5"],
        [b"6"],
        [b"7"],
        [b"8"],
        [b"9"]
    );
}

/// The stub of `feed_char`. It gives the parser one of the byte strings of a slot,
/// and each other character as `feed_char` does.
fn feed_slot(state: &mut TerminalState, parser: &mut Parser, ch: char) {
    match ch {
        DIGIT => feed_digit(state, parser),
        OPTIONAL_DIGIT => {
            if kani::any() {
                feed_digit(state, parser);
            }
        }
        // The `;` is in each branch, because the parser has one state after it and
        // two states before it.
        FIRST_PARAMETER => {
            if kani::any() {
                feed_digit(state, parser);
                if kani::any() {
                    feed_digit(state, parser);
                    state.feed_bytes(parser, b";");
                } else {
                    state.feed_bytes(parser, b";");
                }
            } else {
                state.feed_bytes(parser, b";");
            }
        }
        PLACE => feed_one_of!(state, parser, [b"H"], [b"r"]),
        // One symbolic byte. The parser has more than one state after it for CBMC,
        // thus it is the last byte of a text.
        FINAL => {
            let byte: u8 = kani::any_where(|byte| (0x40..=0x7e).contains(byte));
            state.feed_bytes(parser, &[byte]);
        }
        PRINTED => feed_one_of!(state, parser, [b"a"], [b"\xe6\x97\xa5"], [b"\xcc\x81"]),
        CONTROL => feed_one_of!(
            state, parser,
            [b"\n"], [b"\r"], [b"\t"], [b"\x08"], [b"\x1b" b"7"], [b"\x1b" b"8"], [b"\x1b" b"M"]
        ),
        _ => {
            assert!(ch.is_ascii(), "a character of a text with no slot is ASCII");
            state.feed_bytes(parser, &[ch as u8]);
        }
    }
}

/// The stub of `memchr::memchr`, which `vte` calls in its ground state. The real
/// function finds the features of the processor with the instruction `cpuid`, and
/// Kani cannot run that instruction.
fn first_byte(needle: u8, haystack: &[u8]) -> Option<usize> {
    haystack.iter().position(|byte| *byte == needle)
}

/// The stub of `osc_dispatch`. The proof fails if an input starts an OSC sequence.
fn no_osc(_state: &mut TerminalState) {
    unreachable!("a text of a harness holds an OSC sequence");
}

/// The stub of `first_param_is_a_written_zero`, which reads the bytes of the sequence
/// that runs. [`feed_slot`] does not keep these bytes. The proof fails if an input
/// needs them.
fn no_single_parameter(_state: &TerminalState, _params: &vte::Params) -> bool {
    unreachable!("each CSI sequence of a harness has two parameters");
}

/// The stub of the question if a cell is the second cell of a wide pair.
fn any_continuation(_cell: &Cell) -> bool {
    kani::any()
}

/// The stub of the width of a character in a cell.
fn any_width(_ch: char) -> Option<usize> {
    kani::any()
}

/// The stub of a cell writer with no arguments.
fn write_nothing(_state: &mut TerminalState) {}

/// The stub of a cell writer that takes a count of cells.
fn move_no_cells(_state: &mut TerminalState, _count: usize) {}

/// The stub of a cell writer that takes a first row and a count of rows.
fn move_no_rows(_state: &mut TerminalState, _first: usize, _count: usize) {}

/// The stub of `blank_cells`.
fn blank_no_cells(_state: &mut TerminalState, _row: usize, _columns: Range<usize>) {}

/// The stub of `fill_columns`.
fn fill_nothing(_row: &mut [Cell], _columns: Range<usize>, _cell: &Cell) {}

/// The stub of `repair_wide_pairs_of`.
fn repair_nothing(_row: &mut [Cell], _blank: &Cell) {}

/// The stub of `shift_to_start` and of `shift_to_end`.
fn shift_nothing<T>(_items: &mut [T], _count: usize) {}

/// Gives a new terminal of each size from 1 by 1 to [`SIDE`] by [`SIDE`].
fn new_state() -> TerminalState {
    let mut state = TerminalState::new(SIDE, SIDE, TerminalTheme::black());
    // `new` with a symbolic size makes CBMC run each loop for each size. A cut of
    // the largest grid gives the same state.
    state.width = kani::any_where(|width| (1..=SIDE).contains(width));
    state.height = kani::any_where(|height| (1..=SIDE).contains(height));
    state.scroll_bottom = state.height - 1;
    for row in &mut state.grid {
        row.truncate(state.width);
    }
    while state.grid.len() > state.height {
        // The proof does not need the memory of the row back.
        std::mem::forget(state.grid.pop());
        state.changed_rows.pop();
    }
    state
}

/// Gives each state that obeys the invariant and that has no unfinished sequence.
fn any_state() -> TerminalState {
    let mut state = new_state();
    state.cursor_x = kani::any();
    state.cursor_y = kani::any();
    state.scroll_top = kani::any();
    state.scroll_bottom = kani::any();
    for saved in &mut state.saved {
        saved.x = kani::any();
        saved.y = kani::any();
    }
    state.wrap_pending = kani::any();
    state.autowrap = kani::any();
    state.alt_screen = kani::any();
    // The hypothesis of the induction, and not a precondition of a function: each
    // harness proves the same invariant for the state after its step.
    kani::assume(state.grid_invariant());
    state
}

/// Makes a harness of the first layer. It gives each text to `process_output`, and it
/// does a check of the invariant after the last one.
///
/// A sequence is in more than one text, because the unwind limit is also the limit of
/// the characters of a text.
macro_rules! parser_harness {
    ($(#[$doc:meta])* $name:ident, $start:ident, $($text:expr),+) => {
        $(#[$doc])*
        #[kani::proof]
        // One more than the 4 rows, the 4 columns, and the 4 characters of a text.
        #[kani::unwind(5)]
        #[kani::stub(vte_memchr::memchr::memchr, first_byte)]
        #[kani::stub(TerminalState::feed_char, feed_slot)]
        #[kani::stub(TerminalState::osc_dispatch, no_osc)]
        #[kani::stub(TerminalState::first_param_is_a_written_zero, no_single_parameter)]
        #[kani::stub(TerminalState::blank_cells, blank_no_cells)]
        #[kani::stub(TerminalState::delete_cells, move_no_cells)]
        #[kani::stub(TerminalState::insert_cells, move_no_cells)]
        #[kani::stub(TerminalState::move_rows_up, move_no_rows)]
        #[kani::stub(TerminalState::move_rows_down, move_no_rows)]
        #[kani::stub(TerminalState::repair_wide_pairs, write_nothing)]
        #[kani::stub(Cell::is_wide_continuation, any_continuation)]
        fn $name() {
            let mut state = $start();
            $(
                let result = state.process_output($text);
                assert!(result.is_ok());
                std::mem::forget(result);
            )+
            assert!(state.grid_invariant());
            // The drop of the grid is a loop that the proof does not need.
            std::mem::forget(state);
        }
    };
}

parser_harness!(
    /// Harness 1: one CSI sequence with two parameters of 0 to 2 digits each and
    /// each final byte, from each state that obeys the invariant.
    ///
    /// Two digits give each value up to 99, and each value above [`SIDE`] takes the
    /// same path as 99.
    one_csi_sequence_keeps_the_grid,
    any_state,
    "\x1b[\u{e002}",
    "\u{e001}\u{e001}\u{e004}"
);

parser_harness!(
    /// Harness 2: two CSI sequences, from a new terminal. The first one moves the
    /// cursor or sets the scrolling region.
    ///
    /// Each parameter has one digit, because one digit reaches each row and each
    /// column of the grid.
    two_csi_sequences_keep_the_grid,
    new_state,
    "\x1b[\u{e000};",
    "\u{e000}\u{e003}",
    "\x1b[\u{e000};",
    "\u{e000}\u{e004}"
);

parser_harness!(
    /// Harness 3: one printed character after one CSI sequence, from each state that
    /// obeys the invariant. It covers `put_char` at the last column, a pending wrap,
    /// and a write that cuts a wide pair.
    ///
    /// The CSI sequence is one that moves the cursor or sets the scrolling region,
    /// with one digit for each parameter. Harness 1 proves the other ones.
    a_character_after_a_csi_sequence_keeps_the_grid,
    any_state,
    "\x1b[\u{e000};",
    "\u{e000}\u{e003}",
    "\u{e005}"
);

parser_harness!(
    /// Harness 4: one C0 byte or one escape of two bytes after one CSI sequence, from
    /// each state that obeys the invariant.
    ///
    /// The CSI sequence has the bounds of harness 3.
    a_control_after_a_csi_sequence_keeps_the_grid,
    any_state,
    "\x1b[\u{e000};",
    "\u{e000}\u{e003}",
    "\u{e006}"
);

/// Gives the values that the invariant and the branches of the code outside the cell
/// writers read.
fn place(state: &TerminalState) -> impl PartialEq + use<> {
    (
        (state.width, state.height),
        (state.cursor_x, state.cursor_y),
        (state.scroll_top, state.scroll_bottom),
        state.saved.map(|saved| (saved.x, saved.y)),
        (state.wrap_pending, state.autowrap, state.alt_screen),
        state.character_sets,
    )
}

/// The second layer: each cell writer, from each state that obeys the invariant, with
/// all arguments. A row, a column, and a count can thus be outside the grid.
///
/// One harness holds all of the writers, because the start state is the larger part of
/// the cost.
#[kani::proof]
// One more than the 4 rows.
#[kani::unwind(5)]
#[kani::stub(fill_columns, fill_nothing)]
#[kani::stub(repair_wide_pairs_of, repair_nothing)]
#[kani::stub(shift_to_start, shift_nothing)]
#[kani::stub(shift_to_end, shift_nothing)]
fn each_cell_writer_changes_only_cells() {
    let mut state = any_state();
    let before = place(&state);
    match kani::any() {
        0_u8 => state.blank_cells(kani::any(), kani::any()..kani::any()),
        1 => state.delete_cells(kani::any()),
        2 => state.insert_cells(kani::any()),
        3 => state.repair_wide_pairs(),
        4 => state.move_rows_up(kani::any(), kani::any()),
        _ => state.move_rows_down(kani::any(), kani::any()),
    }
    assert!(place(&state) == before);
    assert!(state.grid_invariant());
    std::mem::forget(state);
}

/// The part of `feed_char` that [`feed_slot`] leaves out: each character, each kind of
/// callback, and each unfinished sequence of at most 4 bytes, which is the longest
/// form of one character.
#[kani::proof]
#[kani::unwind(5)]
fn keep_unfinished_changes_no_place() {
    let mut state = TerminalState::new(1, 1, TerminalTheme::black());
    state.pending = kani::vec::any_vec::<u8, 4>();
    state.track = match kani::any() {
        0_u8 => Track::Elsewhere,
        1 => Track::Escape,
        _ => Track::Csi,
    };
    let before = place(&state);
    let seen = Seen {
        printed: kani::any(),
        ended: kani::any(),
    };
    let ch: char = kani::any();
    let mut utf8 = [0_u8; 4];
    state.keep_unfinished(ch, ch.encode_utf8(&mut utf8).as_bytes(), seen);
    assert!(place(&state) == before);
    std::mem::forget(state);
}

/// Each length of a row up to [`SIDE`], and each range of columns.
#[kani::proof]
#[kani::unwind(5)]
fn fill_columns_does_not_panic() {
    let mut row: [Cell; SIDE] = std::array::from_fn(|_| Cell::default());
    let len: usize = kani::any_where(|len| *len <= SIDE);
    fill_columns(&mut row[..len], kani::any()..kani::any(), &Cell::default());
}

/// Each length of a row up to [`SIDE`], and each content of it.
#[kani::proof]
#[kani::unwind(5)]
#[kani::stub(<char as UnicodeWidthChar>::width, any_width)]
#[kani::stub(Cell::is_wide_continuation, any_continuation)]
fn repair_wide_pairs_of_does_not_panic() {
    let mut row: [Cell; SIDE] = std::array::from_fn(|_| Cell::default());
    let len: usize = kani::any_where(|len| *len <= SIDE);
    repair_wide_pairs_of(&mut row[..len], &Cell::default());
}

/// Each list of at most [`SIDE`] items, and each count.
#[kani::proof]
#[kani::unwind(5)]
fn shift_to_start_moves_each_item_by_the_count() {
    let before: [u8; SIDE] = kani::any();
    let len: usize = kani::any_where(|len| *len <= SIDE);
    let count: usize = kani::any();
    let mut items = before;
    shift_to_start(&mut items[..len], count);
    let at: usize = kani::any();
    if at < len && count < len - at {
        assert!(items[at] == before[at + count]);
    }
}

/// Each list of at most [`SIDE`] items, and each count.
#[kani::proof]
#[kani::unwind(5)]
fn shift_to_end_moves_each_item_by_the_count() {
    let before: [u8; SIDE] = kani::any();
    let len: usize = kani::any_where(|len| *len <= SIDE);
    let count: usize = kani::any();
    let mut items = before;
    shift_to_end(&mut items[..len], count);
    let at: usize = kani::any();
    if at < len && count <= at {
        assert!(items[at] == before[at - count]);
    }
}

/// Each `u16`. An offset of a match arm of the caller, 0 to 15, does not change.
#[kani::proof]
fn sgr_palette_index_keeps_each_offset_of_an_arm() {
    let offset: u16 = kani::any();
    let index = sgr_palette_index(offset);
    if offset <= 15 {
        assert!(u16::from(index) == offset);
    }
}

/// Each list of at most 6 subparameters. The longest form that names a color has 5.
#[kani::proof]
#[kani::unwind(7)]
fn read_colon_color_does_not_panic() {
    let subparams: [u16; 6] = kani::any();
    let len: usize = kani::any_where(|len| *len <= subparams.len());
    let _ = read_colon_color(&subparams[..len]);
}

/// Each list of at most 5 groups, which is one more than the longest form that
/// names a color, and each index. The function reads only the first value of a
/// group, thus a group has at most 2 values.
#[kani::proof]
#[kani::unwind(6)]
fn read_semicolon_color_takes_at_most_the_groups_that_are_left() {
    let values: [[u16; 2]; 5] = kani::any();
    let mut groups: [&[u16]; 5] = [&[]; 5];
    for (group, values) in groups.iter_mut().zip(&values) {
        let len: usize = kani::any_where(|len| *len <= values.len());
        *group = &values[..len];
    }
    let len: usize = kani::any_where(|len| *len <= groups.len());
    let groups = &groups[..len];
    let at: usize = kani::any();
    let (_, taken) = read_semicolon_color(groups, at);
    if at <= groups.len() {
        assert!(taken <= groups.len() - at);
    }
}

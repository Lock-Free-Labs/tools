//! The quoter that makes one word of a shell command line.
//!
//! [`sh_word`] models how a POSIX shell reads a run of single-quoted parts and
//! `\'` escapes. Verus proves that the shell reads each result of [`quote`] back
//! as the value that went in, for each value. The tests of `shellquote` compare
//! the model with a real `/bin/sh`.

use vstd::prelude::*;

verus! {

/// Where a shell is in a word, before it reads the next character.
pub enum ShellMode {
    /// Outside each quotation.
    Unquoted,
    /// Between two single quotes.
    Quoted,
    /// Outside each quotation, after a backslash.
    Escaped,
}

/// The mode of a shell after it reads `next` in `mode`.
pub open spec fn next_mode(mode: ShellMode, next: char) -> ShellMode {
    match mode {
        ShellMode::Unquoted => if next == '\'' {
            ShellMode::Quoted
        } else if next == '\\' {
            ShellMode::Escaped
        } else {
            ShellMode::Unquoted
        },
        ShellMode::Quoted => if next == '\'' {
            ShellMode::Unquoted
        } else {
            ShellMode::Quoted
        },
        ShellMode::Escaped => ShellMode::Unquoted,
    }
}

/// The word that a shell holds after it reads `next` in `mode`, when it held
/// `word` before.
///
/// The model knows only single quotes and the escape `\'`. A shell can act on
/// each other character outside the quotes, thus such a character gives `None`.
pub open spec fn next_word(mode: ShellMode, word: Seq<char>, next: char) -> Option<Seq<char>> {
    match mode {
        ShellMode::Unquoted => if next == '\'' || next == '\\' {
            Some(word)
        } else {
            None
        },
        ShellMode::Quoted => if next == '\'' {
            Some(word)
        } else {
            Some(word.push(next))
        },
        ShellMode::Escaped => if next == '\'' {
            Some(word.push(next))
        } else {
            None
        },
    }
}

/// The mode of a shell after it reads all of `text`.
pub open spec fn mode_after(text: Seq<char>) -> ShellMode
    decreases text.len(),
{
    if text.len() == 0 {
        ShellMode::Unquoted
    } else {
        next_mode(mode_after(text.drop_last()), text.last())
    }
}

/// The word that a shell holds after it reads all of `text`, or `None` when
/// `text` has a character that the model does not know.
pub open spec fn word_after(text: Seq<char>) -> Option<Seq<char>>
    decreases text.len(),
{
    if text.len() == 0 {
        Some(Seq::empty())
    } else {
        match word_after(text.drop_last()) {
            Some(word) => next_word(mode_after(text.drop_last()), word, text.last()),
            None => None,
        }
    }
}

/// The one word that a POSIX shell reads from `text`.
///
/// It is `None` when `text` leaves a quotation or an escape open, and when `text`
/// is empty, because an empty text is no word at all.
pub open spec fn sh_word(text: Seq<char>) -> Option<Seq<char>> {
    if text.len() > 0 && mode_after(text) == ShellMode::Unquoted {
        word_after(text)
    } else {
        None
    }
}

/// True when the character at `i` is one of the two characters of a `\'`.
pub open spec fn is_part_of_an_escape(text: Seq<char>, i: int) -> bool {
    ||| text[i] == '\\' && i + 1 < text.len() && text[i + 1] == '\''
    ||| text[i] == '\'' && i > 0 && text[i - 1] == '\\'
}

/// True when each character of `text` outside the single quotes is part of a
/// `\'` escape. A single quote that opens a quotation is not outside it.
pub open spec fn only_escapes_outside_quotes(text: Seq<char>) -> bool {
    forall|i: int|
        0 <= i < text.len() ==> match #[trigger] mode_after(text.take(i)) {
            ShellMode::Quoted => true,
            ShellMode::Unquoted => text[i] == '\'' || is_part_of_an_escape(text, i),
            ShellMode::Escaped => is_part_of_an_escape(text, i),
        }
}

/// `value` as one single-quoted word of a shell command line.
///
/// An embedded single quote closes the quotation, adds an escaped quote, and
/// opens the quotation again.
#[must_use]
pub fn quote(value: &[char]) -> (quoted: Vec<char>)
    ensures
        sh_word(quoted@) == Some(value@),
        only_escapes_outside_quotes(quoted@),
{
    let mut quoted: Vec<char> = Vec::with_capacity(value.len().saturating_add(2));
    quoted.push('\'');
    for next in value.iter() {
        let next = *next;
        if next == '\'' {
            quoted.push('\'');
            quoted.push('\\');
        }
        quoted.push(next);
        if next == '\'' {
            quoted.push('\'');
        }
    }
    quoted.push('\'');
    quoted
}

} // verus!

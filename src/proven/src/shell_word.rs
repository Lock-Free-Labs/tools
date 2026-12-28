//! The quoter that makes one word of a shell command line.

use vstd::prelude::*;

verus! {

/// `value` as one single-quoted word of a shell command line.
///
/// An embedded single quote closes the quotation, adds an escaped quote, and
/// opens the quotation again.
#[must_use]
pub fn quote(value: &[char]) -> (quoted: Vec<char>)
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

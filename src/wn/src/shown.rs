//! Writing a text from outside `wn` so that it is safe for a terminal.
//!
//! A plan and an answer of `claude` hold text that `wn` did not write. A skill
//! reads the text of each issue, and anybody can write an issue in a public
//! repository. A control character in such a text is a command to the
//! terminal, so `wn` writes it as text, such as `\u{1b}`.
//!
//! [`Shown`] is the one place that holds this rule. A function that takes a
//! [`Shown`] cannot get a raw string.

use std::fmt;

/// A text from outside `wn` that is safe to write to a terminal: each control
/// character prints as text, such as `\u{1b}`.
///
/// A newtype rather than a `String`, because the rule is then a rule of the
/// type and not a rule a caller remembers. [`page`](Shown::page) and
/// [`one_line`](Shown::one_line) are the only ways text gets in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown(String);

impl Shown {
    /// `text` with its lines. A line feed and a tab stay, because they are the
    /// layout of the text.
    #[must_use]
    pub fn page(text: &str) -> Self {
        Self(escaped(text, &['\n', '\t']))
    }

    /// `text` on one line, with one space between its words. No control
    /// character stays.
    #[must_use]
    pub fn one_line(text: &str) -> Self {
        let words: Vec<&str> = text.split_whitespace().collect();
        Self(escaped(&words.join(" "), &[]))
    }

    /// The safe text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Shown {
    /// Writes the safe text, with nothing around it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// `text` with each control character that is not in `kept` written as text.
fn escaped(text: &str, kept: &[char]) -> String {
    let mut written = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_control() && !kept.contains(&character) {
            written.extend(character.escape_default());
        } else {
            written.push(character);
        }
    }
    written
}

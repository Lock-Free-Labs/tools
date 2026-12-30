//! The memory values of a Linux host, from the text of `/proc/meminfo`.
//!
//! Two tools of this workspace each had a private parser of this file, and a third
//! tool needed one. This crate holds the one parser.
//!
//! ```
//! use meminfo::Key;
//!
//! let text = "MemTotal:       16318592 kB\nDirty:              1024 kB\n";
//! assert_eq!(meminfo::kib(text, Key::Dirty), Ok(1024));
//!
//! let error = meminfo::kib(text, Key::Writeback).unwrap_err();
//! assert_eq!(error.to_string(), "the file has no line Writeback");
//! ```
//!
//! # What stays with the caller
//!
//! - **The read of the file.** One tool gets the text from a container on a
//!   different host, thus this crate takes the text and compiles on each platform.
//!   [`PATH`] is the path of the file.
//! - **The name of the file in an error.** [`ParseError`] names the line, and the
//!   caller knows where the text came from.
//!
//! `repo_guards::meminfo_wall` refuses a second parser in this workspace. If a tool
//! needs a different line of the file, add its [`Key`] here.

use std::fmt;

/// The bytes of one kB of the file.
const BYTES_PER_KIB: u64 = 1024;

/// The path of the file on a Linux host.
pub const PATH: &str = "/proc/meminfo";

/// The name of one line of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// The size of the memory that the kernel can use.
    MemTotal,
    /// The memory that new work can get without a swap. Linux 3.14 and later give
    /// it.
    MemAvailable,
    /// The memory that waits for a write to a disk.
    Dirty,
    /// The memory that the kernel writes to a disk now.
    Writeback,
}

impl Key {
    /// Each key that this crate reads.
    pub const ALL: [Self; 4] = [
        Self::MemTotal,
        Self::MemAvailable,
        Self::Dirty,
        Self::Writeback,
    ];

    /// The name as the file writes it, without the `:`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::MemTotal => "MemTotal",
            Self::MemAvailable => "MemAvailable",
            Self::Dirty => "Dirty",
            Self::Writeback => "Writeback",
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The reason why the text gives no value for a [`Key`].
///
/// The message names the line and not the file. It has no full stop, thus a caller
/// can put it into a longer sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The line that the caller asked for.
    key: Key,
    /// The word in the place of the value, or `None` when the file has no such line.
    word: Option<String>,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = self.key;
        match &self.word {
            None => write!(f, "the file has no line {key}"),
            Some(word) => write!(f, "the line {key} holds \"{word}\", which is not a size"),
        }
    }
}

impl std::error::Error for ParseError {}

/// The value of the line `key` of `text`, in kB. The kernel writes `kB` for 1024
/// bytes.
///
/// # Errors
///
/// Returns a [`ParseError`] when `text` has no such line, or when its value is not
/// a whole number that fits in 64 bits.
pub fn kib(text: &str, key: Key) -> Result<u64, ParseError> {
    let rest = text
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find_map(|(name, rest)| (name == key.name()).then_some(rest))
        .ok_or(ParseError { key, word: None })?;
    let word = rest.split_ascii_whitespace().next().unwrap_or_default();
    word.parse().map_err(|_| ParseError {
        key,
        word: Some(word.to_owned()),
    })
}

/// The value of the line `key` of `text`, in bytes. A value that does not fit in 64
/// bits gives the largest count of bytes.
///
/// # Errors
///
/// Returns the [`ParseError`] of [`kib`].
pub fn bytes(text: &str, key: Key) -> Result<u64, ParseError> {
    Ok(kib(text, key)?.saturating_mul(BYTES_PER_KIB))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part of the real file of a Linux host.
    const TEXT: &str = "\
MemTotal:       62258444 kB
MemFree:          612364 kB
MemAvailable:    8138256 kB
Dirty:            114524 kB
Writeback:           484 kB
AnonPages:      30123456 kB
WritebackTmp:         12 kB
";

    #[test]
    fn each_key_gives_the_value_of_its_line() {
        let values = Key::ALL.map(|key| kib(TEXT, key));
        assert_eq!(
            values,
            [Ok(62_258_444), Ok(8_138_256), Ok(114_524), Ok(484)]
        );
    }

    #[test]
    fn a_value_in_bytes_is_1024_for_each_kib() {
        assert_eq!(bytes(TEXT, Key::Dirty), Ok(114_524 * 1024));
        assert_eq!(bytes(TEXT, Key::Writeback), Ok(484 * 1024));
    }

    #[test]
    fn a_count_of_bytes_that_is_too_large_gives_the_largest_count() {
        let text = format!("Dirty: {} kB\n", u64::MAX);
        assert_eq!(bytes(&text, Key::Dirty), Ok(u64::MAX));
    }

    #[test]
    fn a_count_of_bytes_has_the_errors_of_kib() {
        for text in ["", "Dirty: x kB\n"] {
            assert_eq!(bytes(text, Key::Dirty), kib(text, Key::Dirty), "{text}");
        }
    }

    /// `WritebackTmp` starts with `Writeback`, and it is a different value.
    #[test]
    fn a_key_matches_the_whole_name_of_a_line() {
        let text = "WritebackTmp: 12 kB\nNotDirty: 13 kB\nDirty 14 kB\n";
        for key in [Key::Writeback, Key::Dirty] {
            let error = kib(text, key).expect_err(key.name());
            assert_eq!(error.to_string(), format!("the file has no line {key}"));
        }
        let text = "WritebackTmp: 12 kB\nWriteback: 15 kB\n";
        assert_eq!(kib(text, Key::Writeback), Ok(15));
    }

    #[test]
    fn a_missing_line_is_an_error_that_names_the_line() {
        for text in ["", "\n", "MemFree: 612364 kB\n"] {
            for key in Key::ALL {
                let error = kib(text, key).expect_err(text);
                assert_eq!(
                    error.to_string(),
                    format!("the file has no line {}", key.name())
                );
            }
        }
    }

    #[test]
    fn a_value_that_is_not_a_size_is_an_error_that_names_the_line_and_the_value() {
        // The last number is one more than `u64::MAX`.
        for word in ["x", "-1", "2.5", "日本語", "18446744073709551616"] {
            let error = kib(&format!("Dirty: {word} kB\n"), Key::Dirty).expect_err(word);
            assert_eq!(
                error.to_string(),
                format!("the line Dirty holds \"{word}\", which is not a size")
            );
        }
    }

    #[test]
    fn a_line_with_no_value_is_an_error() {
        for text in ["Dirty:", "Dirty:   \nWriteback: 1 kB\n"] {
            let error = kib(text, Key::Dirty).expect_err(text);
            assert_eq!(
                error.to_string(),
                "the line Dirty holds \"\", which is not a size"
            );
        }
    }

    #[test]
    fn the_largest_count_and_a_file_with_carriage_returns_parse() {
        assert_eq!(
            kib(&format!("Dirty: {} kB", u64::MAX), Key::Dirty),
            Ok(u64::MAX)
        );
        assert_eq!(kib("Dirty: 7 kB\r\n", Key::Dirty), Ok(7));
        assert_eq!(kib("Dirty: 7\r\n", Key::Dirty), Ok(7));
    }
}

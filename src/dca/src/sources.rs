//! The parsers of the memory files that `dca` reads. The crate `blockdev` reads the
//! files of the devices.
//!
//! Each function takes the text of one file and reads no file. Thus this module
//! compiles on each platform, and its tests also run on macOS.
//!
//! | Value | Source |
//! | --- | --- |
//! | dirty and writeback bytes | `/proc/meminfo`, through the crate `meminfo` |
//! | the two thresholds | `nr_dirty_background_threshold` and `nr_dirty_threshold` of `/proc/vmstat`, in pages |

use meminfo::Key;
use thiserror::Error;

/// The reason why the text of a file gives no value.
///
/// The message names the line and not the file. It has no full stop, thus a caller
/// can put it into a longer sentence.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Fault {
    /// A line of `/proc/meminfo` is missing or holds no size.
    #[error(transparent)]
    Memory(#[from] meminfo::ParseError),
    /// The file has no line with this name.
    #[error("the file has no line {name}")]
    NoLine {
        /// The name of the line.
        name: &'static str,
    },
    /// The line with this name holds no count.
    #[error("the line {name} holds \"{word}\", which is not a count")]
    NotACount {
        /// The name of the line.
        name: &'static str,
        /// The word in the place of the count.
        word: String,
    },
    /// The one line of a file of a device is too short.
    #[error("line 1 has {found} fields, and dca needs {needed}")]
    TooFewFields {
        /// The number of the fields that the line has.
        found: usize,
        /// The number of the fields that `dca` needs.
        needed: usize,
    },
    /// The one line of a file of a device has a different fault.
    #[error(transparent)]
    Device(blockdev::Fault),
}

impl From<blockdev::Fault> for Fault {
    fn from(fault: blockdev::Fault) -> Self {
        match fault {
            // The crate does not know the tool that needs the fields.
            blockdev::Fault::TooFewFields { found, needed } => Self::TooFewFields { found, needed },
            blockdev::Fault::FieldNotACount { .. } => Self::Device(fault),
        }
    }
}

/// The two thresholds of the dirty memory of the whole host, in pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    /// The kernel starts to write in the background above this count.
    pub background: u64,
    /// Each program that writes must wait above this count.
    pub hard: u64,
}

/// The bytes of one kB of `/proc/meminfo`.
const BYTES_PER_KIB: u64 = 1024;

/// The name of the line of the background threshold in `/proc/vmstat`.
const BACKGROUND_LINE: &str = "nr_dirty_background_threshold";

/// The name of the line of the hard threshold in `/proc/vmstat`.
const HARD_LINE: &str = "nr_dirty_threshold";

/// The value of the line `key` of the text of `/proc/meminfo`, in bytes. A value
/// that does not fit in 64 bits gives the largest count of bytes.
///
/// # Errors
///
/// Returns [`Fault::Memory`] when the text has no such line, or no size in it.
pub fn memory_bytes(meminfo: &str, key: Key) -> Result<u64, Fault> {
    Ok(meminfo::kib(meminfo, key)?.saturating_mul(BYTES_PER_KIB))
}

/// The two thresholds of the text of `/proc/vmstat`.
///
/// # Errors
///
/// Returns a [`Fault`] when one of the two lines is missing or holds no count.
pub fn thresholds(vmstat: &str) -> Result<Thresholds, Fault> {
    Ok(Thresholds {
        background: named_count(vmstat, BACKGROUND_LINE)?,
        hard: named_count(vmstat, HARD_LINE)?,
    })
}

/// The count of the line `name` of `text`.
fn named_count(text: &str, name: &'static str) -> Result<u64, Fault> {
    let mut words = text
        .lines()
        .map(str::split_ascii_whitespace)
        .find_map(|mut words| (words.next() == Some(name)).then_some(words))
        .ok_or(Fault::NoLine { name })?;
    let word = words.next().unwrap_or_default();
    word.parse().map_err(|_| Fault::NotACount {
        name,
        word: word.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part of the real `/proc/vmstat` of a Linux host. The names of the first
    /// two lines are the start of the names that `dca` reads.
    const VMSTAT: &str = "\
nr_dirty 28631
nr_writeback 121
nr_dirtied 91234567
nr_dirty_threshold 2097152
nr_dirty_background_threshold 524288
pgpgin 1234
";

    /// The text of the error of `result`.
    fn message<T: std::fmt::Debug>(result: Result<T, Fault>) -> String {
        result.expect_err("the text does not parse").to_string()
    }

    #[test]
    fn a_memory_value_is_in_bytes() {
        let text = "Dirty:            114524 kB\nWriteback:           484 kB\n";
        assert_eq!(memory_bytes(text, Key::Dirty), Ok(114_524 * 1024));
        assert_eq!(memory_bytes(text, Key::Writeback), Ok(484 * 1024));
    }

    #[test]
    fn a_memory_value_that_is_too_large_gives_the_largest_count() {
        let text = format!("Dirty: {} kB\n", u64::MAX);
        assert_eq!(memory_bytes(&text, Key::Dirty), Ok(u64::MAX));
    }

    #[test]
    fn a_memory_value_that_is_missing_or_wrong_names_its_line() {
        assert_eq!(
            message(memory_bytes("Dirty: 1 kB\n", Key::Writeback)),
            "the file has no line Writeback"
        );
        assert_eq!(
            message(memory_bytes("Dirty: x kB\n", Key::Dirty)),
            "the line Dirty holds \"x\", which is not a size"
        );
    }

    #[test]
    fn the_thresholds_come_from_their_two_lines() {
        assert_eq!(
            thresholds(VMSTAT),
            Ok(Thresholds {
                background: 524_288,
                hard: 2_097_152,
            })
        );
    }

    #[test]
    fn a_missing_threshold_names_its_line() {
        assert_eq!(
            message(thresholds("nr_dirty 1\nnr_dirty_threshold 2\n")),
            "the file has no line nr_dirty_background_threshold"
        );
        assert_eq!(
            message(thresholds("nr_dirty_background_threshold 2\n")),
            "the file has no line nr_dirty_threshold"
        );
    }

    #[test]
    fn a_threshold_that_is_not_a_count_names_its_line_and_its_word() {
        for word in ["x", "-1", "1.5", "18446744073709551616", ""] {
            let text =
                format!("nr_dirty_background_threshold 1\nnr_dirty_threshold {word}\nother 1\n");
            assert_eq!(
                message(thresholds(&text)),
                format!("the line nr_dirty_threshold holds \"{word}\", which is not a count")
            );
        }
    }
}

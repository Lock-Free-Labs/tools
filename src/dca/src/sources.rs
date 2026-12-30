//! The parsers of the files that `dca` reads.
//!
//! Each function takes the text of one file and reads no file. Thus this module
//! compiles on each platform, and its tests also run on macOS.
//!
//! | Value | Source |
//! | --- | --- |
//! | dirty and writeback bytes | `/proc/meminfo`, through the crate `meminfo` |
//! | the two thresholds | `nr_dirty_background_threshold` and `nr_dirty_threshold` of `/proc/vmstat`, in pages |
//! | bytes read and written | fields 3 and 7 of `/sys/block/<dev>/stat`, in units of 512 bytes |
//! | requests in flight | the two fields of `/sys/block/<dev>/inflight`: the reads, then the writes |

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
    /// A field of the one line of a file of a device holds no count.
    #[error("field {field} of line 1 holds \"{word}\", which is not a count")]
    FieldNotACount {
        /// The number of the field, from 1.
        field: usize,
        /// The word in the place of the count.
        word: String,
    },
}

/// The two thresholds of the dirty memory of the whole host, in pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    /// The kernel starts to write in the background above this count.
    pub background: u64,
    /// Each program that writes must wait above this count.
    pub hard: u64,
}

/// The bytes that a device moved since its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transferred {
    /// The bytes that the device read.
    pub read: u64,
    /// The bytes that the device wrote.
    pub written: u64,
}

/// The requests that a device did not complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InFlight {
    /// The reads.
    pub reads: u64,
    /// The writes.
    pub writes: u64,
}

/// The value of the line `key` of the text of `/proc/meminfo`, in bytes. A value
/// that does not fit in 64 bits gives the largest count of bytes.
///
/// # Errors
///
/// Returns [`Fault::Memory`] when the text has no such line, or no size in it.
pub fn memory_bytes(_meminfo: &str, _key: Key) -> Result<u64, Fault> {
    Ok(0)
}

/// The two thresholds of the text of `/proc/vmstat`.
///
/// # Errors
///
/// Returns a [`Fault`] when one of the two lines is missing or holds no count.
pub fn thresholds(_vmstat: &str) -> Result<Thresholds, Fault> {
    Ok(Thresholds {
        background: 0,
        hard: 0,
    })
}

/// The bytes that a device moved, from the text of `/sys/block/<dev>/stat`.
///
/// # Errors
///
/// Returns a [`Fault`] when line 1 has fewer than 7 fields, or when field 3 or
/// field 7 holds no count.
pub fn transferred(_stat: &str) -> Result<Transferred, Fault> {
    Ok(Transferred {
        read: 0,
        written: 0,
    })
}

/// The requests in flight, from the text of `/sys/block/<dev>/inflight`.
///
/// # Errors
///
/// Returns a [`Fault`] when line 1 has fewer than 2 fields, or when one of them
/// holds no count.
pub fn in_flight(_inflight: &str) -> Result<InFlight, Fault> {
    Ok(InFlight {
        reads: 0,
        writes: 0,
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

    /// The real `/sys/block/nvme0n1/stat` of a Linux host.
    const STAT: &str = " 4567890   123456 987654321  1234567 23456789  3456789 1876543210 98765432      157  7654321 99999999        0        0        0        0  1234567  8765432\n";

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

    #[test]
    fn a_unit_of_the_stat_file_is_512_bytes() {
        assert_eq!(
            transferred(STAT),
            Ok(Transferred {
                read: 987_654_321 * 512,
                written: 1_876_543_210 * 512,
            })
        );
    }

    #[test]
    fn a_stat_value_that_is_too_large_gives_the_largest_count() {
        let text = format!("0 0 {max} 0 0 0 {max}", max = u64::MAX);
        assert_eq!(
            transferred(&text),
            Ok(Transferred {
                read: u64::MAX,
                written: u64::MAX,
            })
        );
    }

    #[test]
    fn a_stat_file_that_is_too_short_does_not_parse() {
        assert_eq!(
            message(transferred("1 2 3\n")),
            "line 1 has 3 fields, and dca needs 7"
        );
        assert_eq!(
            message(transferred("")),
            "line 1 has 0 fields, and dca needs 7"
        );
    }

    #[test]
    fn a_stat_field_that_is_not_a_count_is_named() {
        assert_eq!(
            message(transferred("1 2 x 4 5 6 7 8\n")),
            "field 3 of line 1 holds \"x\", which is not a count"
        );
        assert_eq!(
            message(transferred("1 2 3 4 5 6 -7 8\n")),
            "field 7 of line 1 holds \"-7\", which is not a count"
        );
    }

    #[test]
    fn the_reads_in_flight_come_before_the_writes() {
        assert_eq!(
            in_flight("       3      157\n"),
            Ok(InFlight {
                reads: 3,
                writes: 157,
            })
        );
    }

    #[test]
    fn an_inflight_file_that_does_not_parse_names_the_line() {
        assert_eq!(
            message(in_flight("3\n")),
            "line 1 has 1 fields, and dca needs 2"
        );
        assert_eq!(
            message(in_flight("3 y\n")),
            "field 2 of line 1 holds \"y\", which is not a count"
        );
    }
}

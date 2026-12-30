//! The ports that a person selects on the command line.

use std::fmt;
use std::num::ParseIntError;
use std::str::FromStr;

/// The character between the first port and the last port of a range.
const SEPARATOR: char = '-';

/// The numbers of one port, or of a range of ports with its two ends.
///
/// A range has no protocol: port 53 is TCP port 53 and UDP port 53.
///
/// The first port is never above the last port, because [`FromStr`] is the only
/// way to make a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortRange {
    first: u16,
    last: u16,
}

impl PortRange {
    /// Tells whether the range holds one port only.
    #[must_use]
    pub fn is_one_port(self) -> bool {
        self.first == self.last
    }

    /// Tells whether the port `number` is in the range.
    #[must_use]
    pub fn contains(self, number: u16) -> bool {
        (self.first..=self.last).contains(&number)
    }
}

impl fmt::Display for PortRange {
    /// Writes the form that [`FromStr`] reads: `8080` for one port, and
    /// `3000-3999` for more than one.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_one_port() {
            write!(f, "{}", self.first)
        } else {
            write!(f, "{}{SEPARATOR}{}", self.first, self.last)
        }
    }
}

impl FromStr for PortRange {
    type Err = PortRangeError;

    /// Reads one port, for example `8080`, or a range, for example `3000-3999`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (first, last) = text.split_once(SEPARATOR).unwrap_or((text, text));
        let (first, last) = (first.parse()?, last.parse()?);
        if first > last {
            return Err(PortRangeError::Reversed(Self {
                first: last,
                last: first,
            }));
        }
        Ok(Self { first, last })
    }
}

/// Why a text is not a [`PortRange`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortRangeError {
    /// The text has a different form, or a number is too large for a port.
    NotPorts,
    /// The first port is above the last port. The value holds the same two ports
    /// in the correct order.
    Reversed(PortRange),
}

impl From<ParseIntError> for PortRangeError {
    fn from(_: ParseIntError) -> Self {
        Self::NotPorts
    }
}

impl fmt::Display for PortRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPorts => write!(
                f,
                "this is not a port or a range of ports. Write one port, for example `8080`, or \
                 a range, for example `3000-3999`. The largest port is {}",
                u16::MAX
            ),
            Self::Reversed(ports) => {
                write!(f, "the first port is above the last port. Write `{ports}`")
            }
        }
    }
}

impl std::error::Error for PortRangeError {}
